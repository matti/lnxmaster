import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const LOGIN_WINDOW_MS = 90_000;
const WARMUP_MS = 15_000;
const MAX_ACTOR_WAIT_ATTEMPTS = 20;
const GROUP = 'Desktop Entry';
const KEY_WORKSPACE = 'X-Lnxmaster-Workspace';
const KEY_APP_ID = 'X-Lnxmaster-AppId';
const KEY_WM_CLASSES = 'X-Lnxmaster-WMClasses';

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
            if (workspaceNumber === null || workspaceNumber < 1)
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
            });
        }
    } finally {
        enumerator.close(null);
    }

    return rules;
}

function isEligibleWindow(win) {
    if (!win)
        return false;
    if (win.is_override_redirect() || win.is_skip_taskbar())
        return false;
    if (win.get_window_type() !== Meta.WindowType.NORMAL)
        return false;
    if (win.get_transient_for() !== null)
        return false;
    return true;
}

function matchPendingRule(win, pendingRules) {
    if (!isEligibleWindow(win) || pendingRules.size === 0)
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

export class LnxmasterStartupImpl {
    constructor(sessionState) {
        this._state = sessionState;
        this._windowCreatedId = 0;
        this._mapId = 0;
        this._timeoutId = 0;
        this._activeWsChangedId = 0;
        this._warmups = new Map();
        this._pendingWarmupTimers = new Map();
    }

    enable() {
        const state = this._state;

        if (!state.initialized) {
            state.initialized = true;
            state.loginDeadlineUs = GLib.get_monotonic_time() + LOGIN_WINDOW_MS * 1000;
            state.pendingRules = loadStartupRules();

            for (const actor of global.get_window_actors()) {
                const win = actor.meta_window;
                if (!win || state.placedWindows.has(win))
                    continue;
                const rule = matchPendingRule(win, state.pendingRules);
                if (!rule)
                    continue;
                moveWindowToWorkspace(win, rule.workspaceIndex);
                state.placedWindows.set(win, rule.workspaceIndex);
                state.pendingRules.delete(rule.desktopId);
                this._scheduleWarmup(win, rule.workspaceIndex);
            }
        }

        const remainingMs = Math.floor((state.loginDeadlineUs - GLib.get_monotonic_time()) / 1000);
        if (remainingMs <= 0 || (state.pendingRules.size === 0 && state.awaitingMap.size === 0)) {
            if (remainingMs <= 0) {
                state.pendingRules.clear();
                state.awaitingMap.clear();
            }
            return;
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
        this._stopWatching();
        this._cleanupAllWarmups();
    }

    _withinLoginWindow() {
        return GLib.get_monotonic_time() < this._state.loginDeadlineUs;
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
        if (!rule)
            return;

        moveWindowToWorkspace(win, rule.workspaceIndex);
        state.placedWindows.set(win, rule.workspaceIndex);
        state.awaitingMap.add(win);
        state.pendingRules.delete(rule.desktopId);
        this._scheduleWarmup(win, rule.workspaceIndex);
    }

    _onWindowMapped(win) {
        if (!win)
            return;

        const state = this._state;
        if (state.placedWindows.has(win)) {
            const wsIndex = state.placedWindows.get(win);
            moveWindowToWorkspace(win, wsIndex);
            state.awaitingMap.delete(win);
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

        moveWindowToWorkspace(win, rule.workspaceIndex);
        state.placedWindows.set(win, rule.workspaceIndex);
        state.pendingRules.delete(rule.desktopId);
        this._scheduleWarmup(win, rule.workspaceIndex);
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
    }
}
