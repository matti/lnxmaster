// SPDX-License-Identifier: GPL-2.0-or-later
// GNOME Sushi user plugin for instant WebGL 2.0 3D preview with headless f3d fallback.

import Adw from 'gi://Adw';
import Gdk from 'gi://Gdk';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Gtk from 'gi://Gtk';

import {Renderer, ResizePolicy} from 'resource:///org/gnome/NautilusPreviewer/plugin-api-1.js';

let WebKit;
try {
    WebKit = (await import('gi://WebKit?version=6.0')).default;
} catch {
    WebKit = undefined;
}

Gio._promisify(Gio.Subprocess.prototype, 'wait_check_async', 'wait_check_finish');

const FALLBACK_WIDTH = 1200;
const FALLBACK_HEIGHT = 900;
const AZIMUTH_STEP = 45;
const ELEVATION_STEP = 30;
const MIN_DRAG_DISTANCE_PX = 8;

const WEBGL_EXTENSIONS = new Set(['stl', '3mf', 'obj', 'ply', 'off', 'glb']);
const ASSIMP_EXTENSIONS = new Set(['3mf', 'fbx', 'dae', 'off', 'dxf', 'x']);
const OCCT_EXTENSIONS = new Set(['step', 'stp', 'iges', 'igs', 'brep', 'xbf']);
const ALEMBIC_EXTENSIONS = new Set(['abc']);
const DRACO_EXTENSIONS = new Set(['drc']);
const HDF_EXTENSIONS = new Set(['exo', 'ex2', 'vtkhdf', 'nc', 'cdf']);
const Z_UP_EXTENSIONS = new Set([
    'stl', '3mf', 'step', 'stp', 'iges', 'igs', 'brep', 'xbf', 'off', '3ds',
]);

let sharedWebContext = null;
const registeredFiles = new Map();
let tokenSeq = 0;
let renderSeq = 0;

function getExtension(filename) {
    const dot = filename.lastIndexOf('.');
    return dot >= 0 ? filename.slice(dot + 1).toLowerCase() : '';
}

function getViewerHtmlPath() {
    const uri = GLib.Uri.resolve_relative(
        import.meta.url,
        'assets/viewer.html',
        GLib.UriFlags.NONE
    );
    return GLib.filename_from_uri(uri)[0];
}

function ensureWebContext() {
    if (sharedWebContext)
        return sharedWebContext;

    const ctx = new WebKit.WebContext();
    const sm = ctx.get_security_manager();
    sm.register_uri_scheme_as_secure('sushi3d');
    sm.register_uri_scheme_as_cors_enabled('sushi3d');

    const viewerHtmlPath = getViewerHtmlPath();

    ctx.register_uri_scheme('sushi3d', req => {
        try {
            const parsed = GLib.Uri.parse(req.get_uri(), GLib.UriFlags.NONE);
            const path = parsed.get_path() || '';

            if (path === '/viewer.html') {
                const htmlFile = Gio.File.new_for_path(viewerHtmlPath);
                const info = htmlFile.query_info(
                    Gio.FILE_ATTRIBUTE_STANDARD_SIZE,
                    Gio.FileQueryInfoFlags.NONE,
                    null
                );
                const stream = htmlFile.read(null);
                req.finish(stream, info.get_size(), 'text/html');
                return;
            }

            if (path.startsWith('/model/')) {
                const token = path.slice('/model/'.length);
                const file = registeredFiles.get(token);
                if (!file) {
                    req.finish_error(new GLib.Error(
                        Gio.IOErrorEnum,
                        Gio.IOErrorEnum.NOT_FOUND,
                        'Model token not found'
                    ));
                    return;
                }
                const info = file.query_info(
                    Gio.FILE_ATTRIBUTE_STANDARD_SIZE,
                    Gio.FileQueryInfoFlags.NONE,
                    null
                );
                const stream = file.read(null);
                req.finish(stream, info.get_size(), 'application/octet-stream');
                return;
            }

            req.finish_error(new GLib.Error(
                Gio.IOErrorEnum,
                Gio.IOErrorEnum.NOT_FOUND,
                `Unknown sushi3d path: ${path}`
            ));
        } catch (err) {
            req.finish_error(err instanceof GLib.Error
                ? err
                : new GLib.Error(Gio.IOErrorEnum, Gio.IOErrorEnum.FAILED, String(err)));
        }
    });

    sharedWebContext = ctx;
    return ctx;
}

function selectPluginAndUpAxis(filename) {
    const ext = getExtension(filename);

    let plugin = 'native';
    if (ASSIMP_EXTENSIONS.has(ext))
        plugin = 'assimp';
    else if (OCCT_EXTENSIONS.has(ext))
        plugin = 'occt';
    else if (ALEMBIC_EXTENSIONS.has(ext))
        plugin = 'alembic';
    else if (DRACO_EXTENSIONS.has(ext))
        plugin = 'draco';
    else if (HDF_EXTENSIONS.has(ext))
        plugin = 'hdf';

    return {
        plugin,
        zUp: Z_UP_EXTENSIONS.has(ext),
    };
}

function clamp(value, min, max) {
    return Math.max(min, Math.min(max, value));
}

function isCancelled(error, cancellable) {
    if (cancellable?.is_cancelled())
        return true;
    return error instanceof GLib.Error &&
        error.matches(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED);
}

export const Klass = class F3DRenderer extends Adw.Bin {
    static {
        GObject.registerClass({
            Implements: [Renderer],
        }, this);
    }

    #file;
    #useWebGL = false;
    #ready = false;
    #token = null;
    #webView = null;
    #ucm = null;
    #ucmHandlerId = 0;
    #styleHandlerId = 0;

    // Fallback f3d state (for STEP, IGES, FBX, etc.)
    #texture = null;
    #azimuth = 0;
    #elevation = 0;
    #showEdges = false;
    #showGrid = false;
    #renderCancellable = null;
    #activeProc = null;

    constructor(file, _fileInfo, constructProperties = {}) {
        super(constructProperties);

        this.#file = file;
        const ext = getExtension(file.get_basename() || '');
        this.#useWebGL = Boolean(WebKit && WEBGL_EXTENSIONS.has(ext));

        if (this.#useWebGL)
            this.#initWebGL();
        else
            this.#initFallbackF3D();

        this.markInitialized();
    }

    #initWebGL() {
        const ctx = ensureWebContext();
        this.#token = String(++tokenSeq);
        registeredFiles.set(this.#token, this.#file);

        const ucm = new WebKit.UserContentManager();
        ucm.register_script_message_handler('sushi', null);
        this.#ucm = ucm;
        this.#ucmHandlerId = ucm.connect('script-message-received::sushi', (_mgr, value) => {
            const msg = value.to_string();
            if (msg === 'ready') {
                this.#markReadyOnce();
            } else if (msg === 'fullscreen') {
                this.activate_action('win.fullscreen', null);
            } else if (msg.startsWith('error:') && !this.#ready) {
                this.markFailed(new GLib.Error(
                    Gio.IOErrorEnum,
                    Gio.IOErrorEnum.FAILED,
                    msg.slice(6)
                ));
            }
        });

        const webView = new WebKit.WebView({
            web_context: ctx,
            user_content_manager: ucm,
            hexpand: true,
            vexpand: true,
        });
        const settings = webView.get_settings();
        settings.set_enable_webgl(true);
        settings.set_hardware_acceleration_policy(WebKit.HardwareAccelerationPolicy.ALWAYS);

        webView.connect('context-menu', () => true);
        webView.connect('load-failed', (_wv, _event, _uri, err) => {
            if (!this.#ready)
                this.markFailed(err);
        });

        const styleMgr = Adw.StyleManager.get_default();
        this.#styleHandlerId = styleMgr.connect('notify::dark', () => {
            this.#evalViewer(`window.viewerApi?.setDark(${styleMgr.dark ? 'true' : 'false'})`);
        });

        this.#installKeyShortcuts(webView);

        this.#webView = webView;
        this.set_child(webView);
        this._toolbar = this.#buildWebGLToolbar();

        const darkParam = styleMgr.dark ? '1' : '0';
        const nameParam = encodeURIComponent(this.#file.get_basename() || 'model.stl');
        const modelParam = encodeURIComponent(`sushi3d://app/model/${this.#token}`);
        webView.load_uri(`sushi3d://app/viewer.html?model=${modelParam}&name=${nameParam}&dark=${darkParam}`);
    }

    #installKeyShortcuts(widget) {
        const keyCtrl = new Gtk.EventControllerKey({
            propagation_phase: Gtk.PropagationPhase.CAPTURE,
        });
        keyCtrl.connect('key-pressed', (_ctrl, keyval, _keycode, state) => {
            const mods = state & (
                Gdk.ModifierType.CONTROL_MASK |
                Gdk.ModifierType.ALT_MASK |
                Gdk.ModifierType.SUPER_MASK
            );
            if (mods !== 0)
                return false;

            switch (keyval) {
            case Gdk.KEY_Escape:
            case Gdk.KEY_space:
            case Gdk.KEY_q:
            case Gdk.KEY_Q:
                this.activate_action('app.quit', null);
                return true;
            case Gdk.KEY_f:
            case Gdk.KEY_F:
            case Gdk.KEY_F11:
                this.activate_action('win.fullscreen', null);
                return true;
            case Gdk.KEY_o:
            case Gdk.KEY_O:
                this.activate_action('win.open-file', null);
                return true;
            case Gdk.KEY_Left:
                this.activate_action('app.select-left', null);
                return true;
            case Gdk.KEY_Right:
                this.activate_action('app.select-right', null);
                return true;
            case Gdk.KEY_Up:
                this.activate_action('app.select-up', null);
                return true;
            case Gdk.KEY_Down:
                this.activate_action('app.select-down', null);
                return true;
            case Gdk.KEY_F2:
                this.activate_action('app.rename', null);
                return true;
            case Gdk.KEY_Delete:
                this.activate_action('app.trash', null);
                return true;
            case Gdk.KEY_r:
            case Gdk.KEY_R:
                this.#evalViewer('window.viewerApi?.resetView()');
                return true;
            case Gdk.KEY_e:
            case Gdk.KEY_E:
                if (this._wireBtn)
                    this._wireBtn.set_active(!this._wireBtn.active);
                return true;
            case Gdk.KEY_g:
            case Gdk.KEY_G:
                if (this._gridBtn)
                    this._gridBtn.set_active(!this._gridBtn.active);
                return true;
            default:
                return false;
            }
        });
        widget.add_controller(keyCtrl);
    }

    #evalViewer(js) {
        this.#webView?.evaluate_javascript(js, -1, null, null, null, null);
    }

    #buildWebGLToolbar() {
        const box = new Gtk.Box({
            halign: Gtk.Align.CENTER,
            valign: Gtk.Align.END,
            spacing: 4,
        });
        box.add_css_class('osd');
        box.add_css_class('pill-osd');

        const addIconButton = (iconName, tooltip, onClicked) => {
            const btn = new Gtk.Button({
                icon_name: iconName,
                tooltip_text: tooltip,
            });
            btn.add_css_class('circular');
            btn.add_css_class('flat');
            btn.connect('clicked', onClicked);
            box.append(btn);
            return btn;
        };

        const addLabelButton = (label, tooltip, onClicked) => {
            const btn = new Gtk.Button({
                label,
                tooltip_text: tooltip,
            });
            btn.add_css_class('circular');
            btn.add_css_class('flat');
            btn.connect('clicked', onClicked);
            box.append(btn);
            return btn;
        };

        const addToggle = (iconName, tooltip, onToggled) => {
            const btn = new Gtk.ToggleButton({
                icon_name: iconName,
                tooltip_text: tooltip,
            });
            btn.add_css_class('circular');
            btn.add_css_class('flat');
            btn.connect('toggled', () => onToggled(btn.active));
            box.append(btn);
            return btn;
        };

        addIconButton('view-refresh-symbolic', 'Reset view (R)', () => {
            this.#evalViewer('window.viewerApi?.resetView()');
        });
        addLabelButton('F', 'Front view', () => {
            this.#evalViewer("window.viewerApi?.setPreset('front')");
        });
        addLabelButton('S', 'Side view', () => {
            this.#evalViewer("window.viewerApi?.setPreset('side')");
        });
        addLabelButton('T', 'Top view', () => {
            this.#evalViewer("window.viewerApi?.setPreset('top')");
        });

        this._wireBtn = addToggle('applications-graphics-symbolic', 'Toggle wireframe (E)', active => {
            this.#evalViewer(`window.viewerApi?.setWireframe(${active ? 'true' : 'false'})`);
        });
        this._gridBtn = addToggle('view-grid-symbolic', 'Toggle floor grid (G)', active => {
            this.#evalViewer(`window.viewerApi?.setGrid(${active ? 'true' : 'false'})`);
        });
        addToggle('media-playback-start-symbolic', 'Toggle turntable spin', active => {
            this.#evalViewer(`window.viewerApi?.setSpin(${active ? 'true' : 'false'})`);
        });

        return box;
    }

    #markReadyOnce() {
        if (this.#ready || this.cancellable.is_cancelled())
            return;
        this.#ready = true;
        this.markReady();
    }

    #initFallbackF3D() {
        this._picture = new Gtk.Picture({
            content_fit: Gtk.ContentFit.SCALE_DOWN,
            halign: Gtk.Align.CENTER,
            valign: Gtk.Align.CENTER,
            can_shrink: true,
        });

        this._spinner = new Adw.Spinner({
            halign: Gtk.Align.END,
            valign: Gtk.Align.END,
            margin_end: 16,
            margin_bottom: 16,
            visible: false,
        });

        const overlay = new Gtk.Overlay({
            child: this._picture,
        });
        overlay.add_overlay(this._spinner);
        this.set_child(overlay);

        this._toolbar = this.#buildFallbackToolbar();
        this.#setupFallbackGestures();
        this.#renderCurrent();
    }

    #buildFallbackToolbar() {
        const box = new Gtk.Box({
            halign: Gtk.Align.CENTER,
            valign: Gtk.Align.END,
            spacing: 6,
        });
        box.add_css_class('osd');
        box.add_css_class('pill-osd');

        const addButton = (iconName, tooltip, onClicked) => {
            const btn = new Gtk.Button({
                icon_name: iconName,
                tooltip_text: tooltip,
            });
            btn.add_css_class('circular');
            btn.add_css_class('flat');
            btn.connect('clicked', onClicked);
            box.append(btn);
            return btn;
        };

        const addToggle = (iconName, tooltip, onToggled) => {
            const btn = new Gtk.ToggleButton({
                icon_name: iconName,
                tooltip_text: tooltip,
            });
            btn.add_css_class('circular');
            btn.add_css_class('flat');
            btn.connect('toggled', () => onToggled(btn.active));
            box.append(btn);
            return btn;
        };

        addButton('object-rotate-left-symbolic', 'Rotate left 45 deg', () => {
            this.#azimuth = (this.#azimuth - AZIMUTH_STEP) % 360;
            this.#renderCurrent();
        });
        addButton('object-rotate-right-symbolic', 'Rotate right 45 deg', () => {
            this.#azimuth = (this.#azimuth + AZIMUTH_STEP) % 360;
            this.#renderCurrent();
        });
        addButton('go-up-symbolic', 'Tilt up 30 deg', () => {
            this.#elevation = clamp(this.#elevation + ELEVATION_STEP, -85, 85);
            this.#renderCurrent();
        });
        addButton('go-down-symbolic', 'Tilt down 30 deg', () => {
            this.#elevation = clamp(this.#elevation - ELEVATION_STEP, -85, 85);
            this.#renderCurrent();
        });
        addButton('view-refresh-symbolic', 'Reset view', () => {
            this.#azimuth = 0;
            this.#elevation = 0;
            this.#renderCurrent();
        });

        addToggle('applications-graphics-symbolic', 'Toggle mesh edges', active => {
            this.#showEdges = active;
            this.#renderCurrent();
        });
        addToggle('view-grid-symbolic', 'Toggle floor grid', active => {
            this.#showGrid = active;
            this.#renderCurrent();
        });

        return box;
    }

    #setupFallbackGestures() {
        const click = new Gtk.GestureClick();
        click.connect('pressed', (_gesture, numClicks) => {
            if (numClicks === 2)
                this.activate_action('win.fullscreen', null);
        });
        this.add_controller(click);

        const drag = new Gtk.GestureDrag();
        drag.connect('drag-end', (_gesture, offsetX, offsetY) => {
            if (Math.hypot(offsetX, offsetY) < MIN_DRAG_DISTANCE_PX)
                return;
            this.#azimuth = (this.#azimuth - Math.round(offsetX * 0.45)) % 360;
            this.#elevation = clamp(this.#elevation + Math.round(offsetY * 0.35), -85, 85);
            this.#renderCurrent();
        });
        this.add_controller(drag);
    }

    stop() {
        this.#cancelPendingRender();
        if (this.#token !== null) {
            registeredFiles.delete(this.#token);
            this.#token = null;
        }
    }

    cleanup() {
        this.stop();
        if (this.#ucm && this.#ucmHandlerId) {
            this.#ucm.disconnect(this.#ucmHandlerId);
            this.#ucmHandlerId = 0;
            this.#ucm.unregister_script_message_handler('sushi', null);
        }
        if (this.#styleHandlerId) {
            Adw.StyleManager.get_default().disconnect(this.#styleHandlerId);
            this.#styleHandlerId = 0;
        }
        this.#webView = null;
        this._picture?.set_paintable(null);
        this.#texture = null;
    }

    #cancelPendingRender() {
        this.#renderCancellable?.cancel();
        this.#renderCancellable = null;
        if (this.#activeProc) {
            try {
                this.#activeProc.force_exit();
            } catch (_e) {
                // Ignore if process already exited.
            }
            this.#activeProc = null;
        }
        this._spinner?.set_visible(false);
    }

    #renderCurrent() {
        this.#cancelPendingRender();

        if (this.cancellable.is_cancelled())
            return;

        const renderCancellable = new Gio.Cancellable();
        this.#renderCancellable = renderCancellable;

        if (this.#ready)
            this._spinner.set_visible(true);

        this.#runRender(renderCancellable)
            .catch(error => {
                if (isCancelled(error, renderCancellable) || isCancelled(error, this.cancellable))
                    return;
                if (!this.#ready)
                    this.markFailed(error);
                else
                    console.warn('F3D re-render failed:', error);
            })
            .finally(() => {
                if (this.#renderCancellable === renderCancellable)
                    this._spinner?.set_visible(false);
            });
    }

    async #runRender(renderCancellable) {
        const localPath = this.#file.get_path();
        if (!localPath) {
            throw new GLib.Error(
                Gio.IOErrorEnum,
                Gio.IOErrorEnum.NOT_SUPPORTED,
                '3D preview requires a local file path'
            );
        }

        const {plugin, zUp} = selectPluginAndUpAxis(localPath);
        const seq = ++renderSeq;
        const stamp = GLib.get_real_time();
        const tmpPath = GLib.build_filenamev([
            GLib.get_tmp_dir(),
            `sushi-f3d-${stamp}-${seq}.png`,
        ]);

        const argv = [
            'f3d',
            '--no-config',
            `--load-plugins=${plugin}`,
            `--up=${zUp ? '+Z' : '+Y'}`,
            `--camera-direction=${zUp ? '-1,1,-0.5' : '-1,-0.5,-1'}`,
            `--camera-azimuth-angle=${this.#azimuth}`,
            `--camera-elevation-angle=${this.#elevation}`,
            `--resolution=${FALLBACK_WIDTH},${FALLBACK_HEIGHT}`,
            '--anti-aliasing=fxaa',
            '--tone-mapping',
            '--hdri-ambient',
            '--ambient-occlusion',
            '--no-background',
            '--verbose=quiet',
            `--output=${tmpPath}`,
        ];
        if (this.#showEdges)
            argv.push('--edges');
        if (this.#showGrid)
            argv.push('--grid');
        argv.push(localPath);

        const launcher = new Gio.SubprocessLauncher({
            flags: Gio.SubprocessFlags.STDERR_PIPE,
        });
        // Force headless EGL rendering so f3d never opens or flashes a window.
        launcher.unsetenv('DISPLAY');
        launcher.unsetenv('WAYLAND_DISPLAY');

        const proc = launcher.spawnv(argv);
        this.#activeProc = proc;

        try {
            await proc.wait_check_async(renderCancellable);
            if (renderCancellable.is_cancelled() || this.cancellable.is_cancelled())
                return;

            const texture = Gdk.Texture.new_from_filename(tmpPath);
            if (renderCancellable.is_cancelled() || this.cancellable.is_cancelled())
                return;

            this.#texture = texture;
            this._picture.set_paintable(texture);

            if (!this.#ready)
                this.#markReadyOnce();
            else
                this.queue_resize();
        } finally {
            if (this.#activeProc === proc)
                this.#activeProc = null;
            try {
                Gio.File.new_for_path(tmpPath).delete(null);
            } catch (_e) {
                // Ignore cleanup failure when file was not created.
            }
        }
    }

    vfunc_measure(orientation, _for_size) {
        if (this.#useWebGL)
            return super.vfunc_measure(orientation, _for_size);

        const scaleFactor = this._getFractionalScaleFactor();
        const size = orientation === Gtk.Orientation.VERTICAL
            ? this.#texture?.get_height() ?? FALLBACK_HEIGHT
            : this.#texture?.get_width() ?? FALLBACK_WIDTH;
        return [1, Math.max(1, Math.round(size / scaleFactor)), -1, -1];
    }

    get resizePolicy() {
        return this.#useWebGL ? ResizePolicy.MAX_SIZE : ResizePolicy.SCALED;
    }

    get topBarStyle() {
        return Adw.ToolbarStyle.RAISED_BORDER;
    }

    get toolbar() {
        return this._toolbar;
    }

    _getFractionalScaleFactor() {
        const surface = this.get_native()?.get_surface();
        return surface?.get_scale() ?? 1;
    }
};

export const contentTypes = [
    'model/stl',
    'application/sla',
    'model/3mf',
    'application/vnd.ms-3mfdocument',
    'application/vnd.ms-package.3dmanufacturing-3dmodel+xml',
    'model/step',
    'application/vnd.step',
    'model/iges',
    'application/vnd.brep',
    'model/obj',
    'application/prs.wavefront-obj',
    'model/ply',
    'application/vnd.ply',
    'model/gltf-binary',
    'model/gltf+json',
    'model/gltf-json',
    'application/vnd.fbx',
    'application/vnd.dae',
    'application/vnd.3ds',
    'image/x-3ds',
    'application/vnd.off',
    'application/vnd.abc',
    'application/vnd.drc',
    'application/vnd.vtk',
    'application/vnd.vtp',
    'application/vnd.vtu',
    'application/vnd.vti',
    'application/vnd.vtr',
    'application/vnd.vts',
    'application/vnd.vtm',
    'application/vnd.pts',
    'application/vnd.splat',
];
