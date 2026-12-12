import { useEffect, useState } from "react";
import { ipc } from "../../ipc/client";
import { native } from "../../ipc/native";
import { Button } from "../../design-system/Button";
import { Icon } from "../../design-system/Icon";
import { useAppStore } from "../../store/store";
import { useTranslation } from "../../i18n/useTranslation";
import { SettingRow, SettingsSwitch } from "./SettingControls";

const saveEnabled = (fafDebugger: boolean) =>
  ipc.send({ kind: "Settings", command: { type: "patchGame", payload: { patch: { fafDebugger } } } });

/**
 * "Use FAF Debugger when starting Forged Alliance", as in the Java client:
 * the switch, and under it the version on disk with a button that fetches the
 * newest.
 *
 * Switching it on fetches the newest release too, as the Java client does.
 * When that fails and there is no debugger on disk, the switch goes back off,
 * since it would start nothing. With an older copy on disk it stays on: that
 * copy still works, and a failed update is no reason to stop using it.
 *
 * Windows only, where the debugger runs; the caller decides that.
 */
export function FafDebuggerSetting() {
  const { t } = useTranslation();
  const enabled = useAppStore((state) => state.state.settings.game.fafDebugger ?? false);
  // `undefined` while the shell has not answered, `null` with nothing on disk.
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const [updating, setUpdating] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let current = true;
    native.fafDebuggerVersion().then(
      (found) => current && setVersion(found),
      () => current && setVersion(null),
    );
    return () => {
      current = false;
    };
  }, []);

  const update = async (): Promise<boolean> => {
    setUpdating(true);
    setError("");
    try {
      setVersion(await native.updateFafDebugger());
      return true;
    } catch (reason: unknown) {
      setError(t("settings.game.fafDebugger.failed", { reason: String(reason) }));
      return false;
    } finally {
      setUpdating(false);
    }
  };

  const toggle = (on: boolean) => {
    saveEnabled(on);
    if (!on) return;
    void update().then((ok) => {
      if (!ok && (version ?? null) === null) saveEnabled(false);
    });
  };

  const status = updating
    ? t("settings.game.fafDebugger.updating")
    : version === undefined
      ? ""
      : version === null
        ? t("settings.game.fafDebugger.notDownloaded")
        : version === ""
          ? t("settings.game.fafDebugger.versionUnknown")
          : t("settings.game.fafDebugger.version", { version });

  return (
    <>
      <SettingRow
        className="setting-row-with-note"
        label={t("settings.game.fafDebugger")}
        hint={t("settings.game.fafDebuggerHint")}
        badge={<span className="setting-experimental-badge">{t("settings.game.experimentalBadge")}</span>}
      >
        <SettingsSwitch
          checked={enabled}
          onChange={toggle}
          label={t("settings.game.fafDebugger")}
        />
      </SettingRow>
      {/* The copy on disk hangs from the switch without a rule between them,
          the way the Steam note does, so it reads as part of that setting. */}
      <div className="setting-block setting-row-note">
        <div className="settings-save-line">
          <span className="muted">{status}</span>
          <Button onClick={() => void update()} disabled={updating}>
            {t("settings.game.fafDebugger.update")}
          </Button>
        </div>
        {error && (
          <span className="setting-warning" role="status">
            <Icon name="alert" size={14} />
            <span>{error}</span>
          </span>
        )}
      </div>
    </>
  );
}
