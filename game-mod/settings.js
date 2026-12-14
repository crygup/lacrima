(function () {
    "use strict";

    const context = $.GetContextPanel();
    const config = typeof DeadlockLocalConfig === "undefined" ? { revision: "", mods: [] } : DeadlockLocalConfig;
    let nav = null;

    function label(parent, text, css) {
        const panel = $.CreatePanel("Label", parent, "");
        panel.text = text;
        if (css) panel.AddClass(css);
        return panel;
    }

    function section(parent, text) {
        const title = label(parent, text, "CrygupModsLabel");
        title.style.width = "100%";
        title.style.marginTop = "8px";
        title.style.marginBottom = "4px";
        title.style.color = "#86efac";
        return title;
    }

    function addMod(list, mod) {
        const session = DeadlockLocalSession(mod.id);
        const values = session.read(Object.assign({}, mod.values));

        const card = $.CreatePanel("Panel", list, "");
        card.AddClass("CrygupModsCard");
        const row = $.CreatePanel("Button", card, "");
        row.AddClass("CrygupModsRow");
        row.hittestchildren = false;
        label(row, mod.name, "CrygupModsLabel");
        const gear = $.CreatePanel("Panel", row, "");
        gear.AddClass("CrygupModsGear");
        const icon = $.CreatePanel("Image", gear, "");
        icon.AddClass("CrygupModsGearIcon");
        icon.SetImage("s2r://panorama/images/icons/icon_gear.vsvg");
        row.SetPanelEvent("onactivate", function () {
            card.SetHasClass("CrygupModsExpanded", !card.BHasClass("CrygupModsExpanded"));
        });

        const options = $.CreatePanel("Panel", card, "");
        options.AddClass("CrygupModsOptions");
        const controls = [];
        let group = null;
        let setting = null;
        function unavailable(field) {
            if (field.disabled_reason) return field.disabled_reason;
            if (field.requires && values[field.requires] !== 1)
                return field.requires_reason || "Enable the required setting first.";
            return "";
        }
        for (const field of mod.fields) {
            if (field.section) {
                section(options, field.section);
                group = null;
            }
            const next = field.choices.length === 2 && field.choices[0] === "Off"
                && field.choices[1] === "On" ? field.group : null;
            if (!next || group !== next) {
                setting = $.CreatePanel("Panel", options, "");
                setting.AddClass("CrygupModsRow");
                label(setting, next || field.label, "CrygupModsLabel");
            }
            group = next;
            const button = $.CreatePanel("Button", setting, "");
            button.AddClass("CrygupModsChoice");
            if (next) {
                button.style.width = "120px";
                button.style.marginLeft = "6px";
            }
            const current = label(button, "");
            const note = field.disabled_reason || field.requires ? label(options, "", "CrygupModsLabel") : null;
            if (note) note.style.width = "100%";
            controls.push(function () {
                const reason = unavailable(field);
                button.enabled = !reason;
                button.style.opacity = reason ? "0.45" : "1";
                const choice = field.choices[reason ? 0 : values[field.key]] || field.choices[0];
                current.text = next ? (field.option || field.label) + ": " + choice : choice;
                if (note) {
                    note.visible = !!reason;
                    note.text = reason;
                }
            });
            button.SetPanelEvent("onactivate", function () {
                if (unavailable(field)) return;
                values[field.key] = ((values[field.key] || 0) + 1) % field.choices.length;
                for (const refresh of controls) refresh();
                session.write(values);
                const event = JSON.stringify({ revision: config.revision, id: mod.id, values: values });
                $.Msg("DEADLOCK_LOCAL_CONFIG " + event);
                if ($.DispatchEvent) $.DispatchEvent("ClientUI_FireOutput", "DEADLOCK_LOCAL_CONFIG " + event);
            });
        }
        for (const refresh of controls) refresh();
        if (mod.id === "crygup_chat_tools" && Array.isArray(config.quickChat)) addQuickChat(options);
    }

    function addQuickChat(options) {
        const session = DeadlockLocalSession("quickChat");
        const rows = session.read(config.quickChat);
        const title = section(options, "Quick chat");
        let expanded = false;
        const drafts = rows.map(row => Object.assign({}, row));
        const inputs = [];
        const limit = 8;
        if (rows.length < limit) drafts.push({ text: "", key: "", match: false });
        const list = $.CreatePanel("Panel", options, "");
        list.style.width = "100%";
        list.style.flowChildren = "down";
        const namespace = "LacrimaQuickChatKey";
        let listening = null;
        let registered = false;
        function finish(key) {
            const current = listening;
            listening = null;
            if (!current || !current.button.IsValid()) return;
            const button = current.button;
            if (key && nav.selected && options.GetParent().BHasClass("CrygupModsExpanded")
                && button.BHasKeyFocus() && !button.BIsTransparent()) {
                current.draft.key = key;
                current.warn();
            }
            current.label.text = current.draft.key || "Set key";
            button.style.backgroundColor = null;
            button.SetInputNamespace("");
            title.text = "Quick chat";
        }
        function listen(current) {
            const previous = listening;
            finish();
            if (previous === current) return;
            if (!registered) {
                // Only the focused capture button uses this input namespace.
                const keys = Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789");
                for (let i = 1; i <= 12; ++i) keys.push("F" + i);
                for (const key of keys) {
                    $.RegisterKeyBind(namespace, "key_" + key.toLowerCase(), () => finish(key));
                }
                $.RegisterKeyBind(namespace, "key_escape", () => finish());
                registered = true;
            }
            listening = current;
            current.button.SetInputNamespace(namespace);
            current.button.SetFocus();
            current.button.style.backgroundColor = "#86efac55";
            current.label.text = "Press a key";
            title.text = "Quick chat · Press a letter, number or F1 to F12. Esc cancels.";
        }
        function line(parent) {
            const row = $.CreatePanel("Panel", parent, "");
            row.AddClass("CrygupModsRow");
            return row;
        }
        function action(row, text, width, click) {
            const button = $.CreatePanel("Button", row, "");
            button.AddClass("CrygupModsChoice");
            button.style.width = width + "px";
            button.style.marginLeft = "6px";
            button.hittestchildren = false;
            const name = label(button, text);
            button.SetPanelEvent("onactivate", click);
            return name;
        }
        function save(index, phrase) {
            // Keep unfinished edits in the other rows when rebuilding the list.
            inputs.forEach((input, i) => { drafts[i].text = input.text; });
            if (phrase) {
                if (!phrase.text || phrase.text.length > 160 || /[\x00-\x1f\x7f-\x9f]/.test(phrase.text)) {
                    title.text = "Quick chat · Enter a message of up to 160 characters.";
                    return;
                }
                if (!phrase.key || rows.some((p, i) => i !== index && p.key === phrase.key)) {
                    title.text = "Quick chat · Choose an unused key.";
                    return;
                }
                rows[index] = phrase;
                drafts[index] = Object.assign({}, phrase);
            } else {
                rows.splice(index, 1);
                drafts.splice(index, 1);
            }
            if (rows.length < limit && drafts.length === rows.length)
                drafts.push({ text: "", key: "", match: false });
            session.write(rows);
            $.Msg("LACRIMA_QUICK_CHAT " + JSON.stringify({ revision: config.revision, index, phrase }));
            $.DispatchEvent("ClientUI_FireOutput", "LACRIMA_QUICK_CHAT_REFRESH");
            title.text = "Quick chat · " + (phrase ? "Saved" : "Removed");
            render();
        }
        function addRow(parent, index) {
            const saved = rows[index];
            const draft = drafts[index];
            const row = line(parent);
            const input = $.CreatePanel("TextEntry", row, "", { placeholder: "Message to send", maxchars: "160" });
            inputs[index] = input;
            input.style.width = "fill-parent-flow(1.0)";
            input.style.height = "30px";
            input.style.verticalAlign = "center";
            input.style.padding = "4px 10px";
            input.style.fontSize = "17px";
            input.style.color = "#eee1c8";
            input.style.backgroundColor = "#10100dcc";
            input.style.borderRadius = "4px";
            input.style.border = "1px solid #ebd8b52b";
            input.text = draft.text;
            const channel = action(row, draft.match ? "Match" : "Team", 100, () => {
                draft.match = !draft.match;
                channel.text = draft.match ? "Match" : "Team";
            });
            const warning = label(parent, "", "CrygupModsLabel");
            warning.style.width = "100%";
            warning.style.color = "#ffcf83";
            function warn() {
                const key = draft.key;
                const duplicate = rows.some((p, i) => i !== index && p.key === key);
                const used = config.quickChatBindings && config.quickChatBindings[key];
                warning.text = !key ? "" : duplicate
                    ? key + " is already used by another quick chat message. Choose a different key."
                    : used ? key + " is also used by " + used + ". Both actions may run."
                    : config.quickChatBindings ? "" : "Could not check Deadlock keybinds.";
                warning.visible = !!warning.text;
            }
            warn();
            const bind = action(row, draft.key || "Set key", 100, () => listen(current));
            const current = { button: bind.GetParent(), label: bind, draft, warn };
            current.button.SetAcceptsFocus(true);
            current.button.SetPanelEvent("onblur", () => {
                if (listening === current) finish();
            });
            action(row, saved ? "Save" : "Add", 100, () => {
                save(index, Object.assign({}, draft, { text: input.text.trim() }));
            });
            if (saved) action(row, "Remove", 100, () => save(index, null));
            else row.style.paddingRight = "106px";
        }

        function render() {
            finish();
            list.RemoveAndDeleteChildren();
            inputs.length = 0;
            if (rows.length < limit) addRow(list, rows.length);
            else label(line(list), "All 8 shortcuts are in use. Remove one to add a message.", "CrygupModsLabel");
            if (!rows.length) return;

            const toggle = $.CreatePanel("Button", list, "");
            toggle.AddClass("CrygupModsChoice");
            toggle.style.width = "100%";
            toggle.style.marginTop = "4px";
            toggle.style.marginBottom = "4px";
            toggle.style.padding = "0px 12px";
            toggle.hittestchildren = false;
            const caption = label(toggle, "Saved messages (" + rows.length + ")");
            caption.style.horizontalAlign = "left";
            const hint = label(toggle, expanded ? "Hide" : "Show");
            hint.style.horizontalAlign = "right";
            const saved = $.CreatePanel("Panel", list, "");
            saved.style.width = "100%";
            saved.style.flowChildren = "down";
            saved.visible = expanded;
            toggle.SetPanelEvent("onactivate", () => {
                expanded = !expanded;
                saved.visible = expanded;
                hint.text = expanded ? "Hide" : "Show";
                finish();
            });
            for (let i = 0; i < rows.length; i++) addRow(saved, i);
        }
        render();
    }

    function init() {
        if (!context || !context.IsValid()) return;
        const container = context.FindChildTraverse("SettingsContainer");
        const list = context.FindChildTraverse("CrygupModsList");
        const navigation = context.FindChildTraverse("SettingsNavigationButtonsContainer");
        if (!container || !list || !navigation) {
            $.Schedule(0.2, init);
            return;
        }

        list.style.height = "fill-parent-flow(1.0)";
        list.style.overflow = "squish scroll";
        if (config.mods.length === 0) label(list, "No configurable mods are enabled.", "CrygupModsLabel");
        for (const mod of config.mods) addMod(list, mod);

        function update() {
            if (!context.IsValid()) return;
            if (!nav || !nav.IsValid()) {
                nav = $.CreatePanel("RadioButton", navigation, "CrygupModsTab", { group: "SettingsCategory" });
                nav.AddClass("SettingsNavigationButton");
                const background = $.CreatePanel("Panel", nav, "");
                background.AddClass("Background");
                label(nav, "Mods", "SettingsNavigationButtonText");
                nav.SetPanelEvent("onactivate", function () {
                    nav.selected = true;
                    container.SetHasClass("CrygupModsOpen", true);
                });
            }
            const siblings = navigation.Children().filter(panel => panel.paneltype !== "VerticalScrollBar");
            const last = siblings[siblings.length - 1];
            if (last && last !== nav && navigation.MoveChildAfter) navigation.MoveChildAfter(nav, last);
            if (nav.selected !== true) container.SetHasClass("CrygupModsOpen", false);
            $.Schedule(0.2, update);
        }
        update();
    }

    $.Schedule(0, init);
})();
