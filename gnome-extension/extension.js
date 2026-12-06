import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

export default class LnxmasterStartupExtension extends Extension {
    constructor(metadata) {
        super(metadata);
        this._epoch = 0;
        this._impl = null;
        // Persists across screen lock/unlock within a single login session.
        this._sessionState = {
            initialized: false,
            loginDeadlineUs: 0,
            pendingRules: new Map(),
            placedWindows: new WeakMap(),
            awaitingMap: new Set(),
        };
    }

    enable() {
        const epoch = ++this._epoch;
        import(`./impl.js?v=${Date.now()}_${epoch}`)
            .then(mod => {
                if (this._epoch !== epoch)
                    return;
                this._impl = new mod.LnxmasterStartupImpl(this._sessionState);
                this._impl.enable();
            })
            .catch(err => {
                console.error('lnxmaster startup extension load error:', err);
            });
    }

    disable() {
        this._epoch++;
        if (this._impl) {
            this._impl.disable();
            this._impl = null;
        }
    }
}
