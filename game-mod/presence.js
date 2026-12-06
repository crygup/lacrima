(function () {
    const root = $.GetContextPanel();
    const heroes = /* HERO_TABLE */ {};
    const byName = Object.create(null);
    const byAbility = Object.create(null);
    for (const key in heroes) {
        byName[heroes[key][0]] = key;
        byName[$.Localize("#" + key)] = key;
        for (const token of heroes[key][3]) {
            const text = $.Localize("#" + token);
            if (!text || text[0] === "#") continue;
            const name = text.toUpperCase();
            if (!(name in byAbility)) byAbility[name] = key;
            else if (byAbility[name] !== key) byAbility[name] = null;
        }
    }
    const config = DeadlockLocalConfig.mods.find(m => m.id === "crygup_discord_status");
    if (!config) return;
    const session = DeadlockLocalSession(config.id);
    function label(panel, cls) {
        const item = panel && panel.FindChildrenWithClassTraverse(cls)[0];
        return item && item.text || "";
    }
    let hud = root;
    while (hud && hud.paneltype !== "CitadelHud") hud = hud.GetParent();
    let lastLiveHero = "";
    function liveHero() {
        // Use the assigned hero during the ranked reveal, even before the pawn spawns.
        const pregame = hud.FindChildTraverse("Pregame");
        const reveal = pregame && pregame.FindChildTraverse("HeroAbilities");
        if (reveal && reveal.BAscendantHasClass("ShowPregame") &&
            reveal.BAscendantHasClass("State_HeroReveal") && reveal.BAscendantHasClass("HeroLoaded")) {
            const key = Object.keys(heroes).find(key => reveal.BHasClass(key));
            if (key) return key;
        }
        // The scoreboard can keep the original hero after a swap. The signature slots follow the pawn.
        const slots = hud.FindChildTraverse("hud_signature");
        const counts = Object.create(null);
        for (const item of slots ? slots.FindChildrenWithClassTraverse("ability_name") : []) {
            const key = byAbility[(item.text || "").toUpperCase()];
            if (!key) continue;
            counts[key] = (counts[key] || 0) + 1;
            if (counts[key] >= 2) return key;
        }
        return "";
    }
    function currentHero(player) {
        const rowHero = byName[label(player, "HeroName")] || "";
        if (!hud) return rowHero;
        if (["dead", "spec_mode", "deathReplayActive", "replay_playback", "TeamSpectator"].some(cls => hud.BHasClass(cls))) {
            return player ? lastLiveHero || rowHero : "";
        }
        const hero = liveHero();
        if (hero || !player) lastLiveHero = hero;
        if (lastLiveHero || rowHero) return lastLiveHero || rowHero;
        const shop = hud.FindChildTraverse("CitadelHudHeroShop");
        return shop && Object.keys(heroes).find(key => shop.BHasClass(key)) || "";
    }
    function sample() {
        if (!root.IsValid()) return;
        const player = root.FindChildrenWithClassTraverse("LocalPlayer")[0];
        let owner = root;
        while (owner.GetParent()) owner = owner.GetParent();
        const queue = owner.FindChildTraverse("MatchmakingStatus");
        const hero = currentHero(player);
        const values = session.read(config.values);
        const clock = root.FindChildTraverse("GameTime");
        const round = root.FindChildTraverse("StretBrawlContainer");
        const entry = heroes[hero];
        let hideout = entry && $.Localize("#" + entry[1]);
        if (entry && (!hideout || hideout[0] === "#")) hideout = entry[2];
        const stats = ["kills","deaths","assists"].map(k => label(player,k));
        const hideCount = values.hide_hideout_count === 1;
        // The scoreboard has rows only for players in this instance. The Hideout also spawns practice bots.
        const occupants = !hideCount && player && root.BAscendantHasClass("connectedToHideout")
            ? 1 + root.FindChildrenWithClassTraverse("InParty").filter(row =>
                row.paneltype === "CitadelHudTopBarPlayer" && !row.BHasClass("LocalPlayer") && !row.BHasClass("Disconnected")).length
            : 0;
        const state = {queued: !!queue && (queue.BHasClass("State_WaitingForMatch") || queue.BHasClass("State_ConnectingToServer")), ranked: !!queue && queue.BHasClass("MatchMode_Ranked"), hero, name: entry && entry[0], hideout, low: !!player && player.BHasClass("healthLow"),
            hideout_players: occupants, hide_hideout_count: hideCount,
            clock: clock && clock.text, brawl: root.BHasClass("gStreetBrawl"), pve: root.BHasClass("gPVE"),
            round: label(round,"roundTitle"), show_rank: values.rank === 1,
            kda: values.kda === 1 && stats.every(n => /^\d{1,3}$/.test(n)) ? stats.join("/") : ""};
        $.Msg("CRYGUP_STATUS " + JSON.stringify(state));
        $.Schedule(5, sample);
    }
    $.Schedule(0.5, sample);
})();
