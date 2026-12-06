(function () {
    const panel = $.GetContextPanel();
    const config = DeadlockLocalConfig.mods.find(m => m.id === "crygup_discord_status");
    if (!config) return;
    const session = DeadlockLocalSession(config.id);
    let last = "";
    function sample() {
        if (!panel.IsValid()) return;
        const plaque = panel.FindChildTraverse("RankBadgeFramePlaque");
        const label = plaque && plaque.FindChildrenWithClassTraverse("PlaqueSeasonName")[0];
        const rank = session.read(config.values).rank === 1 && label && label.text || "";
        if (rank !== last) { $.Msg("CRYGUP_RANK " + JSON.stringify(rank)); last = rank; }
        $.Schedule(5, sample);
    }
    $.Schedule(1, sample);
})();
