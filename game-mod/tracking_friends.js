// Read the game's direct friends only after the local tracking worker responds.
if ($.GetContextPanel().paneltype === "CitadelFriendsList" && DeadlockLocalConfig.tracker) {
    const panel = $.GetContextPanel();
    const url = DeadlockLocalConfig.tracker;
    function marker(path, loaded) {
        const image = $.CreatePanel("Image", panel, "");
        image.hittest = false;
        image.style.width = "1px";
        image.style.height = "1px";
        image.style.opacity = "0";
        if (loaded) $.RegisterEventHandler("ImageLoaded", image, loaded);
        image.SetImage(url + path + "?t=" + Date.now());
        image.DeleteAsync(10);
    }
    function publish() {
        const list = panel.FindChildTraverse("FriendsCategories");
        if (!list) return;
        const ids = new Set();
        for (const group of list.Children()) {
            if (!group.BHasClass("FriendsCategory") ||
                !["InGame", "Online", "Offline"].some(name => group.BHasClass(name))) continue;
            const entries = group.FindChildTraverse("FriendEntries");
            if (!entries) continue;
            for (const row of entries.Children()) {
                if (row.paneltype !== "CitadelFriendsListEntry") continue;
                // Grouped parties also contain guests. Only use individual account rows.
                const contents = row.FindChildTraverse("MainContents");
                const account = contents && contents.FindChildrenWithClassTraverse("AccountContents")[0];
                const avatar = account && account.FindChildTraverse("AvatarImage");
                const id = Number(avatar && avatar.accountid);
                if (Number.isInteger(id) && id > 0 && id <= 4294967295) ids.add(id.toString(36));
            }
        }
        marker("/roster/" + Array.from(ids).join(".") + ".png");
    }
    function poll() {
        if (!panel.IsValid()) return;
        marker("/ready.png", publish);
        $.Schedule(55, poll);
    }
    $.Schedule(3, poll);
}
