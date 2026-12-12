//! Vault publishing orchestration.

use faf_domain::state::{
    is_safe_folder_name, ModsEvent, NotificationKind, UploadKind, UploadStatus, UploadsCommand,
    UploadsEvent,
};

use crate::runtime::{EventSink, ServiceCtx};
use crate::services::notifications;

pub async fn handle(cmd: UploadsCommand, ctx: &ServiceCtx, out: &EventSink) {
    match cmd {
        UploadsCommand::Open { mut request } => {
            if out.with_state(|state| state.uploads.status.is_busy()) {
                return;
            }
            // A folder picked from disk arrives named after the folder, which
            // is not the name the vault will give it: that is the `name` inside
            // `mod_info.lua` or the scenario, read out of the archive. The
            // dialog printed the folder's name instead, and an author who
            // had named the folder differently was left not trusting the
            // upload (#337). One small file read, done before the dialog opens
            // so it never shows the wrong name first; the name also decides
            // the "new" or "update" badge, which is checked against the vault.
            if let Some(name) = ctx.ports.uploads.subject_name(request.clone()).await {
                request.display_name = name;
            }
            if out.with_state(|state| state.uploads.status.is_busy()) {
                return;
            }
            // The dialog opens now and the picture arrives when it arrives:
            // reading a `.scmap` is a file read and a PNG build, and a dialog
            // that waits for its own illustration is a dialog that stutters.
            out.emit(UploadsEvent::Opened {
                request: request.clone(),
            });
            // The reducer also guards Open atomically if Start raced the read.
            if out.with_state(|state| {
                state.uploads.status.is_busy() || state.uploads.request.as_ref() != Some(&request)
            }) {
                return;
            }
            if request.kind == UploadKind::Mod {
                rescan_mods(ctx, out);
            }
            let uploads = ctx.ports.uploads.clone();
            let sink = out.clone();
            tokio::spawn(async move {
                let data_url = uploads.map_preview(request).await;
                if !data_url.is_empty() {
                    sink.emit(UploadsEvent::PreviewRead { data_url });
                }
            });
        }
        UploadsCommand::Close => out.emit(UploadsEvent::Closed),
        UploadsCommand::SetRanked { ranked } => out.emit(UploadsEvent::RankedChanged { ranked }),
        UploadsCommand::Start => start(ctx, out).await,
        UploadsCommand::Cancel => {
            // Only a publish still in reach is asked to stop; the port then
            // decides at the moment it looks (see `UploadsPort::cancel_publish`)
            // and its stream says how the publish ended, as it always does.
            if out.with_state(|state| state.uploads.status.is_cancellable()) {
                ctx.ports.uploads.cancel_publish();
            }
        }
    }
}

/// Re-read the mods folder while the publish dialog is opening.
///
/// The dialog prints the mod's version and uid, and it took them from the list
/// scanned when the client started. An author who edits `mod_info.lua` and then
/// publishes without restarting was shown the values from before the edit: the
/// report is that publishing "takes the wrong version and UID".
///
/// The archive itself was always current, because it is zipped from the folder
/// at the moment Publish is pressed. What was stale is the last screen before
/// that happens, which is the screen the author checks.
///
/// Off the critical path on purpose. The dialog is already on screen and fills
/// its facts in from the state; a scan that finishes a moment later corrects
/// them in place, and one that fails leaves what was there rather than emptying
/// the dialog. `InstalledLoading` is deliberately not emitted for the same
/// reason: the list is not empty, and saying it is loading would blank the
/// facts the author is reading.
fn rescan_mods(ctx: &ServiceCtx, out: &EventSink) {
    let mods = ctx.ports.mods.clone();
    let sink = out.clone();
    tokio::spawn(async move {
        match mods.list_installed().await {
            Ok(mods) => sink.emit(ModsEvent::InstalledLoaded { mods }),
            Err(reason) => {
                tracing::warn!(%reason, "could not re-read the mods folder for the publish dialog")
            }
        }
    });
}

async fn start(ctx: &ServiceCtx, out: &EventSink) {
    crate::runtime::expect_admitted(crate::runtime::Key::Upload);
    let state = out.with_state(|state| state.uploads.clone());

    // Both reference clients hold a global upload lock. A second publish would
    // fight the first for the same temporary archive path, which is why
    // `Start` is single-flight in the command policy (`Key::Upload`).
    if state.status.is_busy() {
        return;
    }
    let Some(request) = state.request.clone() else {
        return; // The dialog closed before this landed.
    };

    // Checked here as well as in the adapter. The adapter's check is the one
    // that protects the filesystem; this one keeps a bad name from ever
    // reaching a port, and produces the error the user actually sees.
    // A picked folder is exempt: its path is used as given and never joined to
    // a directory of ours, so there is nothing for a name to escape from. The
    // adapter validates it instead.
    if request.source_path.is_none() && !is_safe_folder_name(&request.folder_name) {
        out.emit(UploadsEvent::Progressed {
            status: UploadStatus::failed(format!(
                "“{}” is not a folder name that can be published",
                request.folder_name
            )),
        });
        return;
    }

    let name = if request.display_name.trim().is_empty() {
        request.folder_name.clone()
    } else {
        request.display_name.clone()
    };
    let kind = request.kind;
    let mut updates = ctx.ports.uploads.publish(request).await;

    // The port always ends with a terminal status; treating a stream that
    // closes without one as a failure keeps a panicked task from looking like
    // a successful publish. `Idle` is the third ending: called off before
    // the vault could have it, which is neither.
    let mut last = None;
    while let Some(status) = updates.recv().await {
        last = Some(status.clone());
        out.emit(UploadsEvent::Progressed { status });
    }
    let outcome = match last {
        Some(
            status @ (UploadStatus::Succeeded | UploadStatus::Failed { .. } | UploadStatus::Idle),
        ) => status,
        _ => {
            let failed = UploadStatus::failed("the upload stopped without finishing");
            out.emit(UploadsEvent::Progressed {
                status: failed.clone(),
            });
            failed
        }
    };
    announce_if_hidden(out, kind, &name, &outcome);
}

/// Say how a publish ended when its dialog is no longer there to say it.
///
/// "Cancel" on a running publish only ever hid the dialog: the archive was
/// already on its way and the server finishes what it receives. The author
/// then had no progress and no result anywhere, and could believe the upload
/// had been stopped. The dialog now calls that button "Hide", and this is the
/// other half: the outcome arrives as a notification.
fn announce_if_hidden(out: &EventSink, kind: UploadKind, name: &str, outcome: &UploadStatus) {
    if out.with_state(|state| state.uploads.request.is_some()) {
        return; // The dialog is open and shows the outcome itself.
    }
    let (what, which) = match kind {
        UploadKind::Map => ("Map", "map"),
        UploadKind::Mod => ("Mod", "mod"),
    };
    match outcome {
        UploadStatus::Succeeded => notifications::add_text(
            out,
            NotificationKind::UploadFinished,
            notifications::Text::new(format!("notifications.msg.{which}Published"))
                .with("name", name),
            format!("{what} published"),
            format!("{name} is in the vault."),
            None,
        ),
        UploadStatus::Failed { reason, .. } => notifications::add_text(
            out,
            NotificationKind::Error,
            notifications::Text::new(format!("notifications.msg.{which}NotPublished"))
                .with("name", name)
                .with("reason", reason),
            format!("{what} not published"),
            format!("{name} could not be published: {reason}. Open the upload again to retry."),
            None,
        ),
        _ => {}
    }
}
