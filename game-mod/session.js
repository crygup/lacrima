// Older Discord helpers cannot process the separate Share action.
DeadlockLocalConfig.canShareParty = true;

// Settings popups are recreated. Keep the live choices on their owning UI root.
function DeadlockLocalSession(modId) {
    const key = "deadlock_local_" + DeadlockLocalConfig.revision + "_" + modId;
    let owner = $.GetContextPanel();
    while (owner.GetParent()) owner = owner.GetParent();
    return {
        read: function (defaults) {
            return JSON.parse(owner.GetAttributeString(key, "") || "null") || defaults;
        },
        write: function (values) {
            owner.SetAttributeString(key, JSON.stringify(values));
        },
    };
}

// Older Favorites packages only read the launch list and broadcast edits.
if ($.GetContextPanel().paneltype === "CitadelFriendsList") {
    const panel = $.GetContextPanel();
    const id = "deadlock_friend_favorites";
    const session = DeadlockLocalSession(id);
    DeadlockLocalConfig.friendFavorites = session.read(DeadlockLocalConfig.friendFavorites);
    const event = "ClientUI_FireOutput";
    const handle = $.RegisterForUnhandledEvent(event, message => {
        if (!panel.IsValid()) { $.UnregisterForUnhandledEvent(event, handle); return; }
        const prefix = "DEADLOCK_LOCAL_CONFIG ";
        if (typeof message !== "string" || !message.startsWith(prefix)) return;
        try {
            const change = JSON.parse(message.slice(prefix.length));
            if (change.id === id && change.revision === DeadlockLocalConfig.revision)
                session.write(Object.keys(change.values));
        } catch (_) {}
    });
}
