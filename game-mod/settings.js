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
        for (const field of mod.fields) {
            const setting = $.CreatePanel("Panel", options, "");
            setting.AddClass("CrygupModsRow");
            label(setting, field.label, "CrygupModsLabel");
            const button = $.CreatePanel("Button", setting, "");
            button.AddClass("CrygupModsChoice");
            const current = label(button, field.choices[values[field.key]] || field.choices[0]);
            button.SetPanelEvent("onactivate", function () {
                const index = ((values[field.key] || 0) + 1) % field.choices.length;
                values[field.key] = index;
                current.text = field.choices[index];
                session.write(values);
                const event = JSON.stringify({ revision: config.revision, id: mod.id, values: values });
                $.Msg("DEADLOCK_LOCAL_CONFIG " + event);
                if ($.DispatchEvent) $.DispatchEvent("ClientUI_FireOutput", "DEADLOCK_LOCAL_CONFIG " + event);
            });
        }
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
