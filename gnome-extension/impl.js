import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {WindowMenu} from 'resource:///org/gnome/shell/ui/windowMenu.js';

const LOGIN_WINDOW_MS = 90_000;
const WARMUP_MS = 15_000;
const APP_SETTLE_MS = 20_000;
const MAX_ACTOR_WAIT_ATTEMPTS = 20;
const DEFAULT_AUTOSTART_WORKSPACE_INDEX = 1;
const GROUP = 'Desktop Entry';
const KEY_WORKSPACE = 'X-Lnxmaster-Workspace';
const KEY_APP_ID = 'X-Lnxmaster-AppId';
const KEY_WM_CLASSES = 'X-Lnxmaster-WMClasses';
const BACKGROUND_EXEC_FLAGS = new Set([
    '--hidden',
    '--silent',
    '-silent',
    '--background',
    '--start-in-tray',
    '--start-minimized',
    '--minimized',
    '--minimize',
    '--tray',
    '-autostart',
]);

function hasBackgroundExecFlag(execLine) {
    if (!execLine)
        return false;
    for (const rawTok of execLine.split(/\s+/)) {
        const tok = rawTok.replace(/^['"]|['"]$/g, '');
        if (!tok)
            continue;
        if (BACKGROUND_EXEC_FLAGS.has(tok))
            return true;
        for (const flag of BACKGROUND_EXEC_FLAGS) {
            if (tok.startsWith(`${flag}=`))
                return true;
        }
    }
    return false;
}

const FIRST_REPEAT_WINDOW_MS = 650;
const EC_HOLD_DELAY_MIN_MS = 430;
const HOLD_REPEAT_WINDOW_MS = 450;
const FAST_NATIVE_REPEAT_MS = 60;
const BRIGHTNESS_TICK_MS = 20;
const TARGET_BRIGHTNESS_RATE_PER_SEC = 2.00;
const FIRST_HOLD_BURST_DELTA = 0.35;
const FIRST_HOLD_BURST_DURATION_MS = 180;
const MAX_BURST_DELTA = 0.55;
const MAX_BURST_DURATION_MS = 250;

export function planBrightnessBurst(state, scale, direction, nowMs, nSteps) {
    const baseStep = 1.0 / Math.max(1, nSteps);
    const dt = nowMs - state.lastEventMs;
    const windowMs = state.repeatCount === 0 ? FIRST_REPEAT_WINDOW_MS : HOLD_REPEAT_WINDOW_MS;
    const continuing =
        state.scale === scale &&
        state.direction === direction &&
        state.lastEventMs > 0 &&
        dt >= 0 &&
        dt <= windowMs;

    state.scale = scale;
    state.direction = direction;
    state.lastEventMs = nowMs;

    if (!continuing) {
        state.repeatCount = 0;
        return {totalDelta: baseStep, ticks: 1, intervalMs: 0};
    }

    state.repeatCount += 1;

    if (dt <= FAST_NATIVE_REPEAT_MS)
        return {totalDelta: baseStep, ticks: 1, intervalMs: 0};

    if (state.repeatCount === 1) {
        if (dt < EC_HOLD_DELAY_MIN_MS)
            return {totalDelta: baseStep, ticks: 1, intervalMs: 0};

        const totalDelta = Math.max(baseStep, FIRST_HOLD_BURST_DELTA);
        const ticks = Math.max(2, Math.floor(FIRST_HOLD_BURST_DURATION_MS / BRIGHTNESS_TICK_MS) + 1);
        return {totalDelta, ticks, intervalMs: BRIGHTNESS_TICK_MS};
    }

    const desiredDelta = (dt / 1000.0) * TARGET_BRIGHTNESS_RATE_PER_SEC;
    const totalDelta = Math.max(baseStep, Math.min(MAX_BURST_DELTA, desiredDelta));
    const durationMs = Math.min(dt * 0.94, MAX_BURST_DURATION_MS);
    const ticks = Math.max(2, Math.floor(durationMs / BRIGHTNESS_TICK_MS) + 1);
    return {totalDelta, ticks, intervalMs: BRIGHTNESS_TICK_MS};
}

function createEmptyRepeatState() {
    return {
        scale: null,
        direction: 0,
        lastEventMs: 0,
        repeatCount: 0,
    };
}

class BrightnessRepeatAccelerator {
    constructor() {
        this._enabled = false;
        this._enableEpoch = 0;
        this._proto = null;
        this._origStepUp = null;
        this._origStepDown = null;
        this._repeatState = createEmptyRepeatState();
        this._burstTimerId = 0;
        this._burstScale = null;
        this._burstDestroyId = 0;
    }

    enable() {
        if (this._enabled)
            return;
        this._enabled = true;
        const epoch = ++this._enableEpoch;

        import('resource:///org/gnome/shell/misc/brightnessManager.js')
            .then(mod => {
                if (!this._enabled || this._enableEpoch !== epoch || this._proto)
                    return;
                const proto = mod?.BrightnessScale?.prototype;
                if (!proto || typeof proto.stepUp !== 'function' || typeof proto.stepDown !== 'function')
                    return;

                const accel = this;
                this._proto = proto;
                this._origStepUp = proto.stepUp;
                this._origStepDown = proto.stepDown;

                proto.stepUp = function (...args) {
                    return accel._step(this, 1, accel._origStepUp, args);
                };
                proto.stepDown = function (...args) {
                    return accel._step(this, -1, accel._origStepDown, args);
                };
            })
            .catch(err => {
                console.debug('lnxmaster brightness accelerator skipped:', err);
            });
    }

    disable() {
        this._enabled = false;
        this._enableEpoch++;
        this._cancelBurst();
        this._repeatState = createEmptyRepeatState();

        if (this._proto) {
            this._proto.stepUp = this._origStepUp;
            this._proto.stepDown = this._origStepDown;
            this._proto = null;
            this._origStepUp = null;
            this._origStepDown = null;
        }
    }

    _step(scale, direction, origMethod, args) {
        this._cancelBurst();

        const nSteps = scale?.nSteps;
        if (!Number.isFinite(nSteps) || nSteps <= 0)
            return origMethod.apply(scale, args);

        const nowMs = Math.floor(GLib.get_monotonic_time() / 1000);
        const plan = planBrightnessBurst(this._repeatState, scale, direction, nowMs, nSteps);

        if (plan.ticks <= 1)
            return origMethod.apply(scale, args);

        const tickDelta = plan.totalDelta / plan.ticks;
        scale.value = Math.min(1.0, Math.max(0.0, scale.value + direction * tickDelta));

        const atBoundary = direction > 0 ? scale.value >= 1.0 : scale.value <= 0.0;
        if (atBoundary)
            return undefined;

        let remaining = plan.ticks - 1;
        let expectedValue = scale.value;

        this._burstScale = scale;
        try {
            this._burstDestroyId = scale.connect('destroy', () => {
                this._cancelBurst();
                this._repeatState = createEmptyRepeatState();
            });
        } catch {
            this._burstDestroyId = 0;
        }
        this._burstTimerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, plan.intervalMs, () => {
            if (!this._enabled || this._burstScale !== scale || Math.abs(scale.value - expectedValue) > 0.002) {
                this._clearBurstHandles();
                return GLib.SOURCE_REMOVE;
            }

            scale.value = Math.min(1.0, Math.max(0.0, scale.value + direction * tickDelta));
            expectedValue = scale.value;
            remaining -= 1;

            const reachedBoundary = direction > 0 ? scale.value >= 1.0 : scale.value <= 0.0;
            if (remaining <= 0 || reachedBoundary) {
                this._clearBurstHandles();
                return GLib.SOURCE_REMOVE;
            }

            return GLib.SOURCE_CONTINUE;
        });

        return undefined;
    }

    _clearBurstHandles() {
        this._burstTimerId = 0;
        if (this._burstDestroyId && this._burstScale) {
            try {
                this._burstScale.disconnect(this._burstDestroyId);
            } catch {
                // Ignore if already destroyed.
            }
        }
        this._burstDestroyId = 0;
        this._burstScale = null;
    }

    _cancelBurst() {
        if (this._burstTimerId) {
            GLib.Source.remove(this._burstTimerId);
            this._burstTimerId = 0;
        }
        this._clearBurstHandles();
    }
}

function tryGetBoolean(keyFile, group, key, fallback) {
    try {
        return keyFile.get_boolean(group, key);
    } catch {
        return fallback;
    }
}

function tryGetInteger(keyFile, group, key) {
    try {
        return keyFile.get_integer(group, key);
    } catch {
        return null;
    }
}

function tryGetString(keyFile, group, key) {
    try {
        return keyFile.get_string(group, key).trim();
    } catch {
        return '';
    }
}

function tryGetStringList(keyFile, group, key) {
    try {
        return keyFile.get_string_list(group, key);
    } catch {
        return [];
    }
}

function loadStartupRules() {
    const rules = new Map();
    const autostartPath = GLib.build_filenamev([GLib.get_user_config_dir(), 'autostart']);
    const dir = Gio.File.new_for_path(autostartPath);

    let enumerator;
    try {
        enumerator = dir.enumerate_children(
            'standard::name,standard::type',
            Gio.FileQueryInfoFlags.NONE,
            null
        );
    } catch {
        return rules;
    }

    try {
        let info;
        while ((info = enumerator.next_file(null)) !== null) {
            const name = info.get_name();
            if (!name.endsWith('.desktop'))
                continue;

            const filePath = GLib.build_filenamev([autostartPath, name]);
            const keyFile = new GLib.KeyFile();
            try {
                keyFile.load_from_file(filePath, GLib.KeyFileFlags.NONE);
            } catch {
                continue;
            }

            if (!keyFile.has_group(GROUP))
                continue;
            if (tryGetBoolean(keyFile, GROUP, 'Hidden', false))
                continue;
            if (!tryGetBoolean(keyFile, GROUP, 'X-GNOME-Autostart-enabled', true))
                continue;

            const workspaceNumber = tryGetInteger(keyFile, GROUP, KEY_WORKSPACE);
            if (workspaceNumber !== null) {
                if (workspaceNumber < 1)
                    continue;

                const appId = tryGetString(keyFile, GROUP, KEY_APP_ID);
                const wmClasses = new Set();
                for (const cls of tryGetStringList(keyFile, GROUP, KEY_WM_CLASSES)) {
                    const lower = cls.trim().toLowerCase();
                    if (lower)
                        wmClasses.add(lower);
                }

                rules.set(name, {
                    desktopId: name,
                    appId,
                    wmClasses,
                    workspaceIndex: workspaceNumber - 1,
                    retireAtUs: 0,
                    activePrimaryWindows: new Set(),
                });
                continue;
            }

            if (tryGetString(keyFile, GROUP, KEY_APP_ID))
                continue;
            if (tryGetBoolean(keyFile, GROUP, 'NoDisplay', false))
                continue;

            const execLine = tryGetString(keyFile, GROUP, 'Exec');
            if (hasBackgroundExecFlag(execLine))
                continue;

            const stem = name.slice(0, -'.desktop'.length);
            const appId =
                tryGetString(keyFile, GROUP, 'X-Flatpak') ||
                tryGetString(keyFile, GROUP, 'X-XDP-Autostart') ||
                stem;
            const wmClasses = new Set();
            for (const candidate of [
                tryGetString(keyFile, GROUP, 'StartupWMClass'),
                appId,
                stem,
            ]) {
                const lower = (candidate ?? '').trim().toLowerCase();
                if (lower)
                    wmClasses.add(lower);
            }

            rules.set(name, {
                desktopId: name,
                appId,
                wmClasses,
                workspaceIndex: DEFAULT_AUTOSTART_WORKSPACE_INDEX,
                retireAtUs: 0,
                activePrimaryWindows: new Set(),
            });
        }
    } finally {
        enumerator.close(null);
    }

    return rules;
}

function isPlaceableWindow(win) {
    if (!win || win.is_override_redirect())
        return false;
    const type = win.get_window_type();
    if (type === Meta.WindowType.NORMAL || type === Meta.WindowType.SPLASHSCREEN)
        return true;
    if (type === Meta.WindowType.DIALOG && win.get_transient_for() === null)
        return true;
    return false;
}

function isPrimaryStartupWindow(win) {
    return Boolean(win) &&
        win.get_window_type() === Meta.WindowType.NORMAL &&
        !win.is_skip_taskbar() &&
        win.get_transient_for() === null;
}

function pruneRetiredRules(pendingRules, nowUs) {
    for (const [desktopId, rule] of pendingRules.entries()) {
        if (rule.retireAtUs > 0 && nowUs >= rule.retireAtUs)
            pendingRules.delete(desktopId);
    }
}

function matchPendingRule(win, pendingRules) {
    if (!isPlaceableWindow(win) || pendingRules.size === 0)
        return null;

    pruneRetiredRules(pendingRules, GLib.get_monotonic_time());
    if (pendingRules.size === 0)
        return null;

    const tracker = Shell.WindowTracker.get_default();
    const trackedId = tracker.get_window_app(win)?.get_id() ?? '';
    const sandboxId = typeof win.get_sandboxed_app_id === 'function'
        ? (win.get_sandboxed_app_id() ?? '')
        : '';
    const gtkAppId = typeof win.get_gtk_application_id === 'function'
        ? (win.get_gtk_application_id() ?? '')
        : '';
    const wmClass = (win.get_wm_class?.() ?? '').toLowerCase();
    const wmInstance = (win.get_wm_class_instance?.() ?? '').toLowerCase();

    for (const rule of pendingRules.values()) {
        if (trackedId && trackedId === rule.desktopId)
            return rule;
        if (rule.appId && (sandboxId === rule.appId || gtkAppId === rule.appId))
            return rule;
        if (wmClass && rule.wmClasses.has(wmClass))
            return rule;
        if (wmInstance && rule.wmClasses.has(wmInstance))
            return rule;
    }

    return null;
}

function moveWindowToWorkspace(win, workspaceIndex) {
    const workspaceManager = global.workspace_manager;
    if (workspaceIndex < 0 || workspaceIndex >= workspaceManager.get_n_workspaces())
        return;

    const target = workspaceManager.get_workspace_by_index(workspaceIndex);
    if (target && win.get_workspace() !== target)
        win.change_workspace(target);
}

const SUMMON_DBUS_PATH = '/io/github/matti/Lnxmaster';
const SUMMON_IFACE_XML = `
<node>
  <interface name="io.github.matti.Lnxmaster">
    <method name="SummonWindow">
      <arg type="b" direction="out" name="found"/>
    </method>
    <method name="PinnedWindow">
      <arg type="t" direction="out" name="window_id"/>
      <arg type="s" direction="out" name="wm_class"/>
      <arg type="s" direction="out" name="title"/>
    </method>
  </interface>
</node>
`;

class SummonWindowController {
    constructor(sessionState) {
        this._state = sessionState;
        if (!('summonWindowId' in this._state))
            this._state.summonWindowId = null;
        this._origBuildMenu = null;
        this._dbus = null;
    }

    enable() {
        if (!this._origBuildMenu) {
            const controller = this;
            this._origBuildMenu = WindowMenu.prototype._buildMenu;
            WindowMenu.prototype._buildMenu = function (window) {
                controller._origBuildMenu.call(this, window);
                controller._injectMenuItem(this, window);
            };
        }

        if (!this._dbus) {
            this._dbus = Gio.DBusExportedObject.wrapJSObject(SUMMON_IFACE_XML, this);
            this._dbus.export(Gio.DBus.session, SUMMON_DBUS_PATH);
        }
    }

    disable() {
        if (this._origBuildMenu) {
            WindowMenu.prototype._buildMenu = this._origBuildMenu;
            this._origBuildMenu = null;
        }
        if (this._dbus) {
            this._dbus.unexport();
            this._dbus = null;
        }
    }

    _injectMenuItem(menu, window) {
        if (!window)
            return;
        const type = window.get_window_type();
        if (type === Meta.WindowType.DOCK ||
            type === Meta.WindowType.DESKTOP ||
            type === Meta.WindowType.SPLASHSCREEN)
            return;

        const isPinned =
            this._state.summonWindowId !== null &&
            this._state.summonWindowId === window.get_id();

        const item = new PopupMenu.PopupMenuItem('Summon with Double F11');
        item.setOrnament(isPinned ? PopupMenu.Ornament.CHECK : PopupMenu.Ornament.NONE);
        item.connect('activate', () => {
            this._togglePinned(window);
        });

        const items = typeof menu._getMenuItems === 'function' ? menu._getMenuItems() : [];
        let sepIdx = -1;
        for (let i = items.length - 1; i >= 0; i--) {
            if (items[i] instanceof PopupMenu.PopupSeparatorMenuItem) {
                sepIdx = i;
                break;
            }
        }

        if (sepIdx >= 0) {
            menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem(), sepIdx);
            menu.addMenuItem(item, sepIdx + 1);
        } else {
            menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
            menu.addMenuItem(item);
        }
    }

    _findPinnedWindow() {
        const targetId = this._state.summonWindowId;
        if (targetId === null || targetId === undefined)
            return null;

        const windows = typeof global.display.list_all_windows === 'function'
            ? global.display.list_all_windows()
            : global.get_window_actors().map(actor => actor.meta_window);

        for (const win of windows) {
            if (win && win.get_id() === targetId)
                return win;
        }

        this._state.summonWindowId = null;
        return null;
    }

    _togglePinned(window) {
        const winId = window.get_id();
        if (this._state.summonWindowId === winId) {
            this._state.summonWindowId = null;
            this._showOsd('window-close-symbolic', 'Double F11 cleared');
            return;
        }

        this._state.summonWindowId = winId;
        const rawTitle = (window.get_title?.() ?? '').trim();
        const fallback = (window.get_wm_class?.() ?? '').trim() || 'Window';
        const label = rawTitle || fallback;
        const shortTitle = label.length > 42 ? `${label.slice(0, 39)}...` : label;
        this._showOsd('view-pin-symbolic', `Double F11: ${shortTitle}`);
    }

    PinnedWindow() {
        const win = this._findPinnedWindow();
        if (!win)
            return [0, '', ''];
        return [win.get_id(), win.get_wm_class() ?? '', win.get_title() ?? ''];
    }

    SummonWindow() {
        const win = this._findPinnedWindow();
        if (!win) {
            this._showOsd('dialog-information-symbolic', 'No Double F11 window pinned');
            return false;
        }

        const timestamp = typeof global.display.get_current_time_roundtrip === 'function'
            ? global.display.get_current_time_roundtrip()
            : global.get_current_time();

        const activeWs = global.workspace_manager.get_active_workspace();
        if (activeWs && !win.is_on_all_workspaces() && win.get_workspace() !== activeWs)
            win.change_workspace(activeWs);

        if (win.minimized)
            win.unminimize();

        if (Main.overview.visible)
            Main.overview.hide();

        if (typeof Main.panel?.closeCalendar === 'function')
            Main.panel.closeCalendar();

        win.raise();
        win.activate(timestamp);
        if (global.display.focus_window !== win && typeof win.focus === 'function')
            win.focus(timestamp);

        return true;
    }

    _showOsd(iconName, label) {
        try {
            const monitorIndex = typeof global.display.get_current_monitor === 'function'
                ? global.display.get_current_monitor()
                : Main.layoutManager.primaryIndex;
            const icon = Gio.ThemedIcon.new(iconName);
            if (typeof Main.osdWindowManager.showOne === 'function')
                Main.osdWindowManager.showOne(monitorIndex, icon, label);
            else if (typeof Main.osdWindowManager.show === 'function')
                Main.osdWindowManager.show(monitorIndex, icon, label);
        } catch (err) {
            console.debug('lnxmaster summon OSD skipped:', err);
        }
    }
}

export function isWindowAttentionSource(source) {
    if (!source)
        return false;
    if (source.constructor?.name === 'WindowAttentionSource')
        return true;
    const gtypeName = source.constructor?.$gtype?.name ?? '';
    return gtypeName.endsWith('WindowAttentionSource');
}

// Disconnects GNOME Shell's WindowAttentionHandler so focus-stealing prevention
// does not emit spurious '"<Window>" is ready' notifications for background apps.
class WindowAttentionSuppressor {
    constructor() {
        this._enabled = false;
        this._handler = null;
    }

    enable() {
        if (this._enabled)
            return;
        this._enabled = true;

        const handler = Main.windowAttentionHandler;
        if (handler && typeof global.display?.disconnectObject === 'function') {
            global.display.disconnectObject(handler);
            this._handler = handler;
        }

        this._dismissExistingSources();
    }

    disable() {
        if (!this._enabled)
            return;
        this._enabled = false;

        const handler = this._handler;
        this._handler = null;
        if (
            handler &&
            typeof global.display?.connectObject === 'function' &&
            typeof handler._onWindowDemandsAttention === 'function'
        ) {
            if (typeof global.display.disconnectObject === 'function')
                global.display.disconnectObject(handler);
            global.display.connectObject(
                'window-demands-attention', handler._onWindowDemandsAttention.bind(handler),
                'window-marked-urgent', handler._onWindowDemandsAttention.bind(handler),
                handler);
        }
    }

    _dismissExistingSources() {
        const sources = Main.messageTray?.getSources?.();
        if (!sources)
            return;
        for (const source of [...sources]) {
            if (!isWindowAttentionSource(source))
                continue;
            try {
                source.destroy();
            } catch (err) {
                console.debug('lnxmaster window attention cleanup skipped:', err);
            }
        }
    }
}

export class LnxmasterStartupImpl {
    constructor(sessionState) {
        this._state = sessionState;
        this._windowCreatedId = 0;
        this._mapId = 0;
        this._timeoutId = 0;
        this._activeWsChangedId = 0;
        this._warmups = new Map();
        this._pendingWarmupTimers = new Map();
        this._unmatchedWatchers = new Map();
        this._placedWinWatchers = new Map();
        this._retireTimers = new Map();
        this._brightnessAccel = new BrightnessRepeatAccelerator();
        this._summonWindow = new SummonWindowController(sessionState);
        this._windowAttention = new WindowAttentionSuppressor();
    }

    enable() {
        const state = this._state;
        this._brightnessAccel.enable();
        this._summonWindow.enable();
        this._windowAttention.enable();

        const windows = typeof global.display.list_all_windows === 'function'
            ? global.display.list_all_windows()
            : global.get_window_actors().map(actor => actor.meta_window);

        if (!state.initialized) {
            state.initialized = true;
            state.loginDeadlineUs = GLib.get_monotonic_time() + LOGIN_WINDOW_MS * 1000;
            state.pendingRules = loadStartupRules();

            for (const win of windows) {
                if (!win || state.placedWindows.has(win))
                    continue;
                const rule = matchPendingRule(win, state.pendingRules);
                if (!rule)
                    continue;
                const isMapped = typeof win.mapped === 'boolean'
                    ? win.mapped
                    : Boolean(win.get_compositor_private?.()?.visible);
                this._placeWindow(win, rule, isMapped);
            }
        }

        const nowUs = GLib.get_monotonic_time();
        pruneRetiredRules(state.pendingRules, nowUs);
        const remainingMs = Math.floor((state.loginDeadlineUs - nowUs) / 1000);
        if (remainingMs <= 0 || (state.pendingRules.size === 0 && state.awaitingMap.size === 0)) {
            if (remainingMs <= 0) {
                state.pendingRules.clear();
                state.awaitingMap.clear();
            }
            return;
        }

        for (const rule of state.pendingRules.values()) {
            if (rule.retireAtUs > 0)
                this._scheduleRuleRetireTimer(rule);
        }

        for (const win of state.awaitingMap)
            this._watchPlacedWindow(win, null);

        for (const win of windows) {
            if (win && !state.placedWindows.has(win) && isPlaceableWindow(win))
                this._watchUnmatchedWindow(win);
        }

        this._windowCreatedId = global.display.connect('window-created', (_display, win) => {
            this._onWindowCreated(win);
        });
        this._mapId = global.window_manager.connect('map', (_wm, actor) => {
            this._onWindowMapped(actor?.meta_window);
        });
        this._timeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, remainingMs, () => {
            this._timeoutId = 0;
            state.pendingRules.clear();
            state.awaitingMap.clear();
            this._stopWatching();
            return GLib.SOURCE_REMOVE;
        });
    }

    disable() {
        this._windowAttention.disable();
        this._summonWindow.disable();
        this._brightnessAccel.disable();
        this._stopWatching();
        this._cleanupAllWarmups();
    }

    _withinLoginWindow() {
        return GLib.get_monotonic_time() < this._state.loginDeadlineUs;
    }

    _scheduleRuleRetireTimer(rule) {
        this._clearRetireTimer(rule.desktopId);
        const nowUs = GLib.get_monotonic_time();
        const delayMs = Math.max(1, Math.floor((rule.retireAtUs - nowUs) / 1000));
        const timerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, delayMs, () => {
            this._retireTimers.delete(rule.desktopId);
            const state = this._state;
            if (state.pendingRules.get(rule.desktopId) === rule)
                state.pendingRules.delete(rule.desktopId);
            this._maybeFinish();
            return GLib.SOURCE_REMOVE;
        });
        this._retireTimers.set(rule.desktopId, timerId);
    }

    _clearRetireTimer(desktopId) {
        const timerId = this._retireTimers.get(desktopId);
        if (timerId) {
            GLib.Source.remove(timerId);
            this._retireTimers.delete(desktopId);
        }
    }

    _placeWindow(win, rule, isMapped) {
        const state = this._state;
        moveWindowToWorkspace(win, rule.workspaceIndex);
        state.placedWindows.set(win, rule.workspaceIndex);
        if (!isMapped)
            state.awaitingMap.add(win);

        if (!isPrimaryStartupWindow(win)) {
            if (!isMapped)
                this._watchPlacedWindow(win, null);
            return;
        }

        this._scheduleWarmup(win, rule.workspaceIndex);

        if (rule.workspaceIndex === 0) {
            this._clearRetireTimer(rule.desktopId);
            state.pendingRules.delete(rule.desktopId);
            if (!isMapped)
                this._watchPlacedWindow(win, null);
            return;
        }

        rule.activePrimaryWindows ??= new Set();
        rule.activePrimaryWindows.add(win);

        if (rule.retireAtUs === 0) {
            const settleDeadlineUs = GLib.get_monotonic_time() + APP_SETTLE_MS * 1000;
            rule.retireAtUs = Math.min(state.loginDeadlineUs, settleDeadlineUs);
            this._scheduleRuleRetireTimer(rule);
        }

        this._watchPlacedWindow(win, rule);
    }

    _watchPlacedWindow(win, rule) {
        if (this._placedWinWatchers.has(win))
            return;
        const unmanagedId = win.connect('unmanaged', () => {
            this._unwatchPlacedWindow(win);
            const state = this._state;
            state.awaitingMap.delete(win);
            if (rule) {
                rule.activePrimaryWindows?.delete(win);
                const currentRule = state.pendingRules.get(rule.desktopId);
                if (
                    currentRule === rule &&
                    (rule.activePrimaryWindows?.size ?? 0) === 0 &&
                    currentRule.retireAtUs > 0 &&
                    GLib.get_monotonic_time() < currentRule.retireAtUs
                ) {
                    this._clearRetireTimer(rule.desktopId);
                    currentRule.retireAtUs = 0;
                }
            }
            this._maybeFinish();
        });
        this._placedWinWatchers.set(win, unmanagedId);
    }

    _unwatchPlacedWindow(win) {
        const unmanagedId = this._placedWinWatchers.get(win);
        if (!unmanagedId)
            return;
        this._placedWinWatchers.delete(win);
        try {
            win.disconnect(unmanagedId);
        } catch {
            // Ignore if already destroyed.
        }
    }

    _watchUnmatchedWindow(win) {
        if (!win || this._unmatchedWatchers.has(win) || this._state.placedWindows.has(win))
            return;

        const onChanged = () => {
            const state = this._state;
            if (!this._withinLoginWindow()) {
                this._unwatchUnmatchedWindow(win);
                return;
            }
            const rule = matchPendingRule(win, state.pendingRules);
            if (!rule)
                return;
            this._unwatchUnmatchedWindow(win);
            this._placeWindow(win, rule, false);
            this._maybeFinish();
        };

        const entry = {
            wmClassId: win.connect('notify::wm-class', onChanged),
            gtkAppId: win.connect('notify::gtk-application-id', onChanged),
            unmanagedId: win.connect('unmanaged', () => {
                this._unwatchUnmatchedWindow(win);
            }),
        };
        this._unmatchedWatchers.set(win, entry);
    }

    _disconnectUnmatchedEntry(win, entry) {
        for (const id of [entry.wmClassId, entry.gtkAppId, entry.unmanagedId]) {
            if (!id)
                continue;
            try {
                win.disconnect(id);
            } catch {
                // Ignore if already destroyed.
            }
        }
    }

    _unwatchUnmatchedWindow(win) {
        const entry = this._unmatchedWatchers.get(win);
        if (!entry)
            return;
        this._unmatchedWatchers.delete(win);
        this._disconnectUnmatchedEntry(win, entry);
    }

    _onWindowCreated(win) {
        const state = this._state;
        if (!this._withinLoginWindow()) {
            state.pendingRules.clear();
            state.awaitingMap.clear();
            this._stopWatching();
            return;
        }

        const rule = matchPendingRule(win, state.pendingRules);
        if (!rule) {
            if (isPlaceableWindow(win))
                this._watchUnmatchedWindow(win);
            return;
        }

        this._placeWindow(win, rule, false);
        this._maybeFinish();
    }

    _onWindowMapped(win) {
        if (!win)
            return;

        this._unwatchUnmatchedWindow(win);

        const state = this._state;
        if (state.placedWindows.has(win)) {
            const wsIndex = state.placedWindows.get(win);
            moveWindowToWorkspace(win, wsIndex);
            state.awaitingMap.delete(win);
            if (isPrimaryStartupWindow(win))
                this._scheduleWarmup(win, wsIndex);
            this._maybeFinish();
            return;
        }

        if (!this._withinLoginWindow()) {
            state.pendingRules.clear();
            state.awaitingMap.clear();
            this._stopWatching();
            return;
        }

        const rule = matchPendingRule(win, state.pendingRules);
        if (!rule)
            return;

        this._placeWindow(win, rule, true);
        this._maybeFinish();
    }

    // Temporarily attaches an imperceptible 1x1 mapped Clutter.Clone so Mutter
    // keeps the inactive-workspace window unsuspended and sends wl_surface.frame
    // callbacks while the app finishes rendering its startup UI into the overview
    // thumbnail texture. Destroyed automatically after WARMUP_MS or when the user
    // visits that workspace, so there is zero ongoing battery impact.
    _scheduleWarmup(win, targetWorkspaceIndex) {
        if (this._warmups.has(win) || this._pendingWarmupTimers.has(win))
            return;
        if (targetWorkspaceIndex === global.workspace_manager.get_active_workspace_index())
            return;

        const actor = win.get_compositor_private?.();
        if (actor) {
            this._attachWarmupClone(win, actor, targetWorkspaceIndex);
            return;
        }

        let attempts = 0;
        const timerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 100, () => {
            attempts++;
            const currentActor = win.get_compositor_private?.();
            if (currentActor) {
                this._pendingWarmupTimers.delete(win);
                this._attachWarmupClone(win, currentActor, targetWorkspaceIndex);
                return GLib.SOURCE_REMOVE;
            }
            if (attempts >= MAX_ACTOR_WAIT_ATTEMPTS) {
                this._pendingWarmupTimers.delete(win);
                return GLib.SOURCE_REMOVE;
            }
            return GLib.SOURCE_CONTINUE;
        });
        this._pendingWarmupTimers.set(win, timerId);
    }

    _attachWarmupClone(win, actor, targetWorkspaceIndex) {
        if (this._warmups.has(win))
            return;
        if (targetWorkspaceIndex === global.workspace_manager.get_active_workspace_index())
            return;
        if (typeof actor.is_destroyed === 'function' && actor.is_destroyed())
            return;

        const clone = new Clutter.Clone({
            source: actor,
            width: 1,
            height: 1,
            x: 0,
            y: 0,
            opacity: 1,
            reactive: false,
        });
        Main.uiGroup.add_child(clone);

        const entry = {
            actor,
            clone,
            targetWorkspaceIndex,
            destroyId: 0,
            timeoutId: 0,
        };

        entry.destroyId = actor.connect('destroy', () => {
            entry.destroyId = 0;
            this._cleanupWarmup(win);
        });
        entry.timeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, WARMUP_MS, () => {
            entry.timeoutId = 0;
            this._cleanupWarmup(win);
            return GLib.SOURCE_REMOVE;
        });

        this._warmups.set(win, entry);

        if (!this._activeWsChangedId) {
            this._activeWsChangedId = global.workspace_manager.connect(
                'active-workspace-changed',
                () => this._onActiveWorkspaceChanged()
            );
        }
    }

    _onActiveWorkspaceChanged() {
        const activeIndex = global.workspace_manager.get_active_workspace_index();
        for (const [win, entry] of [...this._warmups.entries()]) {
            if (entry.targetWorkspaceIndex === activeIndex)
                this._cleanupWarmup(win);
        }
    }

    _cleanupWarmup(win) {
        const entry = this._warmups.get(win);
        if (!entry)
            return;
        this._warmups.delete(win);

        if (entry.timeoutId) {
            GLib.Source.remove(entry.timeoutId);
            entry.timeoutId = 0;
        }
        if (entry.destroyId) {
            entry.actor.disconnect(entry.destroyId);
            entry.destroyId = 0;
        }
        if (entry.clone) {
            const clone = entry.clone;
            entry.clone = null;
            clone.destroy();
        }

        if (this._warmups.size === 0 && this._activeWsChangedId) {
            global.workspace_manager.disconnect(this._activeWsChangedId);
            this._activeWsChangedId = 0;
        }
    }

    _cleanupAllWarmups() {
        for (const timerId of this._pendingWarmupTimers.values())
            GLib.Source.remove(timerId);
        this._pendingWarmupTimers.clear();

        for (const win of [...this._warmups.keys()])
            this._cleanupWarmup(win);

        if (this._activeWsChangedId) {
            global.workspace_manager.disconnect(this._activeWsChangedId);
            this._activeWsChangedId = 0;
        }
    }

    _maybeFinish() {
        const state = this._state;
        if (state.pendingRules.size === 0 && state.awaitingMap.size === 0)
            this._stopWatching();
    }

    _stopWatching() {
        if (this._windowCreatedId) {
            global.display.disconnect(this._windowCreatedId);
            this._windowCreatedId = 0;
        }
        if (this._mapId) {
            global.window_manager.disconnect(this._mapId);
            this._mapId = 0;
        }
        if (this._timeoutId) {
            GLib.Source.remove(this._timeoutId);
            this._timeoutId = 0;
        }
        for (const [win, entry] of this._unmatchedWatchers.entries())
            this._disconnectUnmatchedEntry(win, entry);
        this._unmatchedWatchers.clear();
        for (const [win, unmanagedId] of this._placedWinWatchers.entries()) {
            try {
                win.disconnect(unmanagedId);
            } catch {
                // Ignore if already destroyed.
            }
        }
        this._placedWinWatchers.clear();
        for (const timerId of this._retireTimers.values())
            GLib.Source.remove(timerId);
        this._retireTimers.clear();
    }
}
