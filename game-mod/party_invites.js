(function () {
    "use strict";
    const hud = $.GetContextPanel();
    let owner = hud;
    while (owner.GetParent()) owner = owner.GetParent();
    let sharing = false;
    let attempt = 0;
    let opener;
    let watchedCopy;

    function inHideout() {
        for (let panel = hud; panel; panel = panel.GetParent()) {
            if (panel.BHasClass("connectedToHideout")) return true;
        }
        return false;
    }

    function popup() {
        const code = owner.FindChildTraverse("CreatedPartyCodePanel");
        for (let panel = code; panel; panel = panel.GetParent()) {
            if (panel.paneltype === "PopupJoinOrCreateParty") {
                if (panel.visible && !panel.BHasClass("Hidden")) return panel;
                break;
            }
        }
        return null;
    }

    function stopSharing() {
        if (sharing) $.Msg("CRYGUP_PARTY {}");
        sharing = false;
    }

    function heartbeat() {
        if (!sharing) return;
        const members = owner.FindChildTraverse("PartyMembersList");
        if (!members) { stopSharing(); return; }
        const slots = members.Children().filter(slot => slot.BHasClass("PartyMember"));
        const size = 1 + slots.filter(slot => !slot.BHasClass("Empty") && !slot.BHasClass("Invited")).length;
        if (!slots.length) { stopSharing(); return; }
        $.Msg("CRYGUP_PARTY " + JSON.stringify({size: size, capacity: 1 + slots.length}));
    }

    function watchPartyCode() {
        if (!hud.IsValid() || !inHideout()) return;
        const party = popup();
        if (!party) return;
        const copy = party.FindChildTraverse("CopyButton");
        const code = party.FindChildTraverse("CreatedPartyCodePanel");
        if (!copy || !code || code.BHasClass("Hide") || !copy.enabled) return;
        if (copy !== watchedCopy) {
            watchedCopy = copy;
            $.RegisterEventHandler("Activated", copy, function () {
                if (!hud.IsValid() || !inHideout()) return false;
                $.Msg("CRYGUP_PARTY_COPY");
                sharing = true;
                heartbeat();
                return false;
            });
        }
        // Capture a newly available code once, through the game's normal Copy action.
        if (!sharing) $.DispatchEvent("Activated", copy, "mouse");
    }

    function join() {
        if (!hud.IsValid() || !inHideout()) return;
        const current = ++attempt;
        if (!popup()) $.DispatchEvent("CitadelShowJoinOrCreatePartyPopup");
        let ready = false;
        function check(remaining) {
            if (!hud.IsValid() || current !== attempt || !inHideout()) return;
            const party = popup();
            const field = party && party.FindChildTraverse("JoinCodeTextEntry");
            if (field && field.visible && field.enabled) {
                if (!ready) {
                    if (field.text) return;
                    field.SetFocus();
                    if (field.BHasKeyFocus()) { ready = true; $.Msg("CRYGUP_JOIN_READY"); }
                } else if (!field.BHasKeyFocus()) {
                    return;
                } else if (/^[A-Z0-9]{5}$/.test(field.text)) {
                    $.Msg("CRYGUP_JOIN_TYPED");
                    return;
                }
            } else if (ready) { return; }
            if (remaining) $.Schedule(0.1, () => check(remaining - 1));
        }
        $.Schedule(0, () => check(80));
    }

    $.RegisterKeyBind("", "key_f13", join);
    function refresh() {
        if (!hud.IsValid()) return;
        if (inHideout()) {
            $.Msg("CRYGUP_JOIN_LISTENING");
            if (!opener || !opener.IsValid()) {
                opener = owner.FindChildTraverse("JoinCreateParty");
                if (opener) $.RegisterEventHandler("Activated", opener, function () {
                    $.Schedule(0.1, watchPartyCode);
                    return false;
                });
            }
            watchPartyCode();
            heartbeat();
        } else {
            stopSharing();
        }
        $.Schedule(5, refresh);
    }

    for (const event of ["CitadelPartyJoined", "CitadelPartyLeft"]) {
        const handler = $.RegisterForUnhandledEvent(event, function () {
            if (!hud.IsValid()) { $.UnregisterForUnhandledEvent(event, handler); return; }
            stopSharing();
            $.Schedule(0.1, watchPartyCode);
        });
    }
    $.Schedule(0.5, refresh);
})();
