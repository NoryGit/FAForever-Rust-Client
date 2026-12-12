// The single bridge for desktop-shell capabilities that are not domain commands.
// Feature code stays unaware of Tauri packages, which keeps it browser-testable
// and gives architecture checks one explicit native boundary to enforce.

import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  ClientNotification,
  LogPreview,
  MapAnalysis,
  MarkedMapPreview,
  NotificationDisplay,
  NotificationPopupBatch,
  NotificationPopupCard,
  PickRequest,
  UnitIconNames,
  WebviewEngine,
} from "./bindings";

// What the shell's commands take and answer with, generated from the Rust
// definitions like the rest of `bindings.ts`, and handed on from here so
// feature code keeps one import for the native boundary.
export type {
  LogIssue,
  LogPreview,
  MapAnalysis,
  MapLayerPicture,
  MarkedMapPreview,
  NotificationPopupBatch,
  NotificationPopupCard,
  WebviewEngine,
} from "./bindings";

/** The installed game's pictures, as addresses an `<img>` loads. */
export interface UnitIcons {
  /** By upper-case blueprint id. */
  units: Record<string, string>;
  /**
   * By lower-case strategic icon name, `icon_land1_directfire`, then by
   * lower-case faction: the icon in that faction's colour.
   */
  strategic: Record<string, Record<string, string>>;
}

/** The factions the shell draws strategic icons for (`FACTION_COLOURS`). */
const ICON_FACTIONS = ["uef", "aeon", "cybran", "seraphim"];

/** The shell's `UNIT_ICON_SCHEME`, which serves one picture per request. */
const UNIT_ICON_SCHEME = "unit-icon";

/** The shell's `OFFICIAL_MAP_SCHEME`: a base-game map's picture out of the original game. */
const OFFICIAL_MAP_SCHEME = "official-map";

/**
 * Whether `url` is one of `native.officialMapPreviewUrl`'s addresses:
 * `http://official-map.localhost/…` on Windows, `official-map://localhost/…`
 * elsewhere. Only this client's own windows can load one.
 */
export function isOfficialMapPreviewUrl(url: string): boolean {
  return url.startsWith(`http://${OFFICIAL_MAP_SCHEME}.localhost/`) || url.startsWith(`${OFFICIAL_MAP_SCHEME}://`);
}

/** Mirrors the arms of `log_directory` in the Tauri shell. `ice` is the adapters' own log folder. */
export type LogKind = "game" | "client" | "ice";

/** Mirrors the arms of `faf_app::infra::client_folder`. */
export type ClientFolder =
  | "maps"
  | "mods"
  | "replays"
  | "vault"
  | "gameCache"
  | "gamePrefs"
  | "gamePrefsBackups";

export const native = {
  /**
   * A base-game map's 256 pixel picture, read out of the original game's
   * `.scmap` by the shell (`infra::official_map_preview`), as an address an
   * `<img>` loads. It answers 404 where the game or the map is not found.
   * `null` outside the desktop shell, where there is no scheme to ask.
   */
  officialMapPreviewUrl(folderName: string): string | null {
    if (!/^(scmp|x1mp)_\d{3}$/i.test(folderName) || !isTauri()) return null;
    return convertFileSrc(folderName.toLowerCase(), OFFICIAL_MAP_SCHEME);
  },

  /** Read a fixed enhancement asset through the same bounded icon cache. */
  enhancementIconUrl(faction: string, name: string): string | null {
    if (!/^(uef|aeon|cybran|seraphim)$/.test(faction) || !/^[a-z0-9_]+$/.test(name)) return null;
    return convertFileSrc(`enhancement-${faction}_${name}`, UNIT_ICON_SCHEME);
  },
  showNotificationPopup(cards: NotificationPopupCard[], dismissLabel: string, preview = false, holdPreview = false): Promise<void> {
    return invoke("show_notification_popup", { cards, dismissLabel, preview, holdPreview });
  },
  notificationDisplays(): Promise<NotificationDisplay[]> {
    return invoke("notification_displays");
  },
  notificationPopupSnapshot(): Promise<NotificationPopupBatch> {
    return invoke("notification_popup_snapshot");
  },
  onNotificationPopup(handler: (batch: NotificationPopupBatch) => void): Promise<() => void> {
    return listen<NotificationPopupBatch>("notifications://popup", (event) => handler(event.payload));
  },
  notificationPopupSize(revision: number, height: number): Promise<void> {
    return invoke("notification_popup_size", { revision, height });
  },
  notificationPopupPainted(revision: number): Promise<void> {
    return invoke("notification_popup_painted", { revision });
  },
  notificationPopupInteract(id: string, interaction: "activate" | "dismiss" | "expire"): Promise<void> {
    return invoke("notification_popup_interact", { id, interaction });
  },
  nextNotificationActivation(acknowledgedId?: string): Promise<ClientNotification | null> {
    return invoke("notification_popup_next_activation", { acknowledgedId });
  },
  onNotificationActivation(handler: () => void): Promise<() => void> {
    return listen("notifications://activation-ready", handler);
  },
  onNotificationInteraction(handler: (event: { id: string; interaction: "activate" | "dismiss" | "expire" }) => void): Promise<() => void> {
    return listen<{ id: string; interaction: "activate" | "dismiss" | "expire" }>("notifications://interact", (event) => handler(event.payload));
  },
  /** Whether the game is in front; flashes its taskbar entry unless `flash` is false. */
  gameNotificationAttention(activate = false, flash = true): Promise<boolean> {
    return invoke("game_notification_attention", { activate, flash });
  },

  openLogFolder(kind: LogKind): Promise<void> {
    return invoke("open_log_folder", { kind });
  },

  /** Reveal one of the client's own directories (or `game.prefs`). */
  openClientFolder(kind: ClientFolder): Promise<void> {
    return invoke("open_client_folder", { kind });
  },

  /**
   * Copy a picked sound file into the client's own sounds directory.
   *
   * Resolves to the name it was stored under, which is what the settings hold.
   * Not always the name that was picked: a collision gets a numbered suffix
   * rather than replacing a sound somebody had already chosen.
   */
  importNotificationSound(path: string): Promise<string> {
    return invoke<string>("import_notification_sound", { path });
  },

  /** The sounds the player has added, by name. */
  listNotificationSounds(): Promise<string[]> {
    return invoke<string[]>("list_notification_sounds");
  },

  /** Copy a picked picture in as the background; resolves to its stored name (#439). */
  importBackgroundImage(path: string): Promise<string> {
    return invoke<string>("import_background_image", { path });
  },

  /** The stored background's bytes, for the page to show. Raw, not JSON. */
  readBackgroundImage(name: string): Promise<ArrayBuffer> {
    return invoke<ArrayBuffer>("read_background_image", { name });
  },

  /**
   * An installed map's clean picture and where its mass, hydros and spawns
   * are. Rejects when the map is not installed or its files cannot be read,
   * which callers treat as "show the picture they already had".
   */
  readMarkedMapPreview(folderName: string): Promise<MarkedMapPreview> {
    return invoke<MarkedMapPreview>("read_marked_map_preview", { folderName });
  },

  /**
   * Every unit's build icon and every strategic icon from the installed game
   * (`infra::unit_icons`), as addresses on the shell's `unit-icon` scheme: the
   * shell decodes a picture when an `<img>` asks for it, so only the icons on
   * screen cost anything.
   */
  async readUnitIcons(): Promise<UnitIcons> {
    const names = await invoke<UnitIconNames>("unit_icons");
    const address = (name: string) => convertFileSrc(name, UNIT_ICON_SCHEME);
    return {
      units: Object.fromEntries(names.units.map((id) => [id, address(`unit-${id}`)])),
      strategic: Object.fromEntries(
        names.strategic.map((icon) => [
          icon,
          Object.fromEntries(ICON_FACTIONS.map((faction) => [faction, address(`strategic-${faction}-${icon}`)])),
        ]),
      ),
    };
  },

  /**
   * An installed map's pathing regions per layer and its reclaim, drawn over
   * its preview (`infra::map_analysis`). A few megabytes of pictures, read
   * when the dialog opens.
   */
  readMapAnalysis(folderName: string): Promise<MapAnalysis> {
    return invoke<MapAnalysis>("map_analysis", { folderName });
  },

  /**
   * One stored sound's bytes, for the page to decode. Raw, not JSON, as for
   * the background, and a buffer of its own on every call, which
   * `decodeAudioData` needs: it takes the buffer it decodes.
   */
  readNotificationSound(name: string): Promise<ArrayBuffer> {
    return invoke<ArrayBuffer>("read_notification_sound", { name });
  },

  // No "remove a sound" here: removal is the backend's
  // `RemoveNotificationSound`, which clears every setting that plays the sound
  // and saves before the file goes. A native delete would skip that.

  /**
   * Where a client folder is, for a file dialog to start in.
   *
   * Resolves the same way `openClientFolder` does. Rejects when the folder
   * cannot be created, which callers treat as "no preference" rather than an
   * error worth showing: a picker in the wrong place still works.
   */
  clientFolderPath(kind: ClientFolder): Promise<string> {
    return invoke<string>("client_folder_path", { kind });
  },

  /**
   * Open one installed map's or mod's own folder (#643). The backend accepts
   * only a folder directly inside the client's maps or mods directory.
   */
  openInstalledFolder(kind: "maps" | "mods", folderName: string): Promise<void> {
    return invoke("open_installed_folder", { kind, folderName });
  },

  /** Reveal a specific cached game version folder. */
  openVersionFolder(name: string): Promise<void> {
    return invoke("open_version_folder", { name });
  },

  readLatestLog(kind: LogKind): Promise<LogPreview | null> {
    return invoke<LogPreview | null>("read_latest_log", { kind });
  },

  revealReplay(path: string): Promise<void> {
    return invoke("reveal_replay", { path });
  },

  /**
   * Let the player pick a file (or, with `directory`, a folder). Null when
   * they cancelled. The only way to get a path the backend will accept.
   */
  selectFile(options: PickRequest): Promise<string | null> {
    return invoke<string | null>("pick_path", { request: options });
  },

  /** Pick a folder rather than a file. Same dialog, `directory` mode. */
  selectDirectory(defaultPath?: string): Promise<string | null> {
    return invoke<string | null>("pick_path", { request: { directory: true, defaultPath } });
  },

  openUrl(url: string): Promise<void> {
    return openUrl(url);
  },

  /**
   * The short date pattern of the user's regional format (`dd.MM.yyyy`), or
   * null where the system has none. See `shared/format/systemDate.ts`.
   */
  systemDatePattern(): Promise<string | null> {
    return invoke<string | null>("system_date_pattern");
  },

  /**
   * How many map generators the client would run side by side for maps of
   * this size when the count is left to it, from the computer's cores and
   * the memory free right now.
   */
  mapGeneratorAutomaticInstances(mapSize: number | null): Promise<number> {
    return invoke<number>("map_generator_automatic_instances", { mapSize });
  },

  /**
   * The version of FAF's debugger on disk: null before it has been
   * downloaded, an empty string when its version is unknown.
   */
  fafDebuggerVersion(): Promise<string | null> {
    return invoke<string | null>("faf_debugger_version");
  },

  /** Download the newest FAF debugger, resolving with its version. */
  updateFafDebugger(): Promise<string> {
    return invoke<string>("update_faf_debugger");
  },

  /** Which engine the interface is being rendered by. */
  webviewEngine(): Promise<WebviewEngine> {
    return invoke<WebviewEngine>("webview_engine");
  },

  isWindowFocused(): Promise<boolean> {
    return getCurrentWindow().isFocused();
  },

  /**
   * Flash the taskbar button (issue 641), the way Windows marks a window that
   * wants looking at. Informational rather than critical: on Windows it flashes
   * the button until the window comes forward instead of the whole frame
   * forever; on macOS it bounces the dock icon once.
   */
  requestAttention(): Promise<void> {
    return getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
  },

  async ensureNotificationPermission(): Promise<boolean> {
    if (await isPermissionGranted()) return true;
    return (await requestPermission()) === "granted";
  },

  sendNotification(title: string, body: string): void {
    sendNotification({ title, body });
  },

  /**
   * Scale the whole interface, as the browser's own zoom would.
   *
   * Deliberately the webview's zoom rather than a CSS transform: it keeps
   * layout, pointer coordinates and `window.innerWidth` in one coordinate
   * space, so code that mixes `getBoundingClientRect` with viewport dimensions
   * keeps working. Failures are swallowed by the caller, because a webview that
   * refuses to zoom is not a reason to fail startup.
   */
  setZoom(factor: number): Promise<void> {
    return getCurrentWebview().setZoom(factor);
  },

  /**
   * Listen for window close confirmation requests when Forged Alliance is running.
   */
  onRequestExitConfirm(handler: () => void): Promise<() => void> {
    return listen("app://request-exit-confirm", () => handler());
  },

  /**
   * Listen for native window resize events.
   */
  onWindowResized(handler: (size: { width: number; height: number }) => void): Promise<() => void> {
    return getCurrentWindow().onResized((event) => handler(event.payload));
  },

  /** Terminate the application process cleanly. */
  exitApp(): Promise<void> {
    return invoke("exit_app");
  },

  /**
   * Tell the shell the page has loaded and its close confirmation is
   * listening. Until it hears this, after a start, a crash or a reload, it
   * asks natively instead (`src-tauri/src/exit.rs`).
   */
  pageReady(): Promise<void> {
    return invoke("page_ready");
  },

  /**
   * Tell the shell the close confirmation has stopped listening (unmounted by
   * the error screen, or the page is unloading), so a close during a game is
   * asked natively again instead of sent to nobody.
   */
  pageGone(): Promise<void> {
    return invoke("page_gone");
  },

  closeWindow(): Promise<void> {
    return invoke("exit_app");
  },
};
