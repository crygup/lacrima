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
