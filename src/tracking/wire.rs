// Wire fields from Valve’s citadel_gcmessages_common.proto, as used by Record.
use prost::Message;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Message, Serialize)]
pub(super) struct Envelope {
    #[prost(uint32, tag = "1")]
    pub(super) version: u32,
    #[prost(message, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) details: Option<Details>,
    #[prost(uint64, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) match_id: Option<u64>,
}

#[derive(Message, Serialize)]
pub(super) struct Details {
    #[prost(message, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) info: Option<Game>,
}

#[derive(Message, Serialize)]
pub(super) struct Game {
    #[prost(uint32, tag = "1")]
    pub(super) duration_s: u32,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) outcome: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) winning_team: Option<u32>,
    #[prost(message, repeated, tag = "4")]
    pub(super) players: Vec<Player>,
    #[prost(uint32, tag = "5")]
    pub(super) start_time: u32,
    #[prost(uint64, tag = "6")]
    pub(super) match_id: u64,
    #[prost(uint32, tag = "9")]
    pub(super) game_mode: u32,
    #[prost(uint32, tag = "10")]
    pub(super) queue_mode: u32,
    #[prost(uint32, tag = "32")]
    pub(super) bot_difficulty: u32,
    #[prost(bool, tag = "27")]
    pub(super) not_scored: bool,
    #[prost(message, repeated, tag = "11")]
    pub(super) objectives: Vec<Objective>,
    #[prost(message, repeated, tag = "14")]
    pub(super) match_pauses: Vec<Pause>,
    #[prost(message, repeated, tag = "19")]
    pub(super) mid_boss: Vec<MidBoss>,
    #[prost(uint32, optional, tag = "23")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team0_badge: Option<u32>,
    #[prost(uint32, optional, tag = "24")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team1_badge: Option<u32>,
    #[prost(uint32, optional, tag = "25")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) game_mode_version: Option<u32>,
    #[prost(uint32, repeated, tag = "28")]
    pub(super) team_scores: Vec<u32>,
    #[prost(message, repeated, tag = "33")]
    pub(super) street_brawl_rounds: Vec<BrawlRound>,
    #[prost(uint32, optional, tag = "34")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ranked_type: Option<u32>,
    #[prost(uint32, optional, tag = "35")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rank_interval: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Player {
    #[prost(uint32, tag = "1")]
    pub(super) account_id: u32,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) slot: Option<u32>,
    #[prost(message, repeated, tag = "3")]
    pub(super) deaths_timeline: Vec<Death>,
    #[prost(message, repeated, tag = "4")]
    pub(super) items: Vec<Item>,
    #[prost(message, repeated, tag = "5")]
    pub(super) samples: Vec<Sample>,
    #[prost(uint32, optional, tag = "6")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team: Option<u32>,
    #[prost(uint32, optional, tag = "8")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kills: Option<u32>,
    #[prost(uint32, optional, tag = "9")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deaths: Option<u32>,
    #[prost(uint32, optional, tag = "10")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) assists: Option<u32>,
    #[prost(uint32, optional, tag = "11")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_worth: Option<u32>,
    #[prost(uint32, tag = "12")]
    pub(super) hero_id: u32,
    #[prost(uint32, optional, tag = "13")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_hits: Option<u32>,
    #[prost(uint32, optional, tag = "14")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) denies: Option<u32>,
    #[prost(uint32, optional, tag = "15")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ability_points: Option<u32>,
    #[prost(uint32, optional, tag = "17")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) assigned_lane: Option<u32>,
    #[prost(uint32, optional, tag = "18")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) level: Option<u32>,
    #[prost(message, repeated, tag = "20")]
    pub(super) abilities: Vec<Ability>,
    #[prost(uint32, optional, tag = "28")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) mvp_rank: Option<u32>,
    #[prost(message, optional, tag = "32")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) rank: Option<Rank>,
}

#[derive(Message, Serialize)]
pub(super) struct Rank {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) badge: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Death {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
    #[prost(uint32, optional, tag = "9")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) killer_slot: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Item {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
    #[prost(uint32, tag = "2")]
    pub(super) item_id: u32,
    #[prost(uint32, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) upgrade_id: Option<u32>,
    #[prost(uint32, optional, tag = "4")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sold_time_s: Option<u32>,
    #[prost(uint32, optional, tag = "5")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) flags: Option<u32>,
    #[prost(uint32, optional, tag = "6")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) imbued_ability_id: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) upgrade_info: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Ability {
    #[prost(uint32, tag = "1")]
    pub(super) ability_id: u32,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) value: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Objective {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) legacy_objective_id: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
    #[prost(uint32, optional, tag = "4")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) creep_damage: Option<u32>,
    #[prost(uint32, optional, tag = "5")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) creep_damage_mitigated: Option<u32>,
    #[prost(uint32, optional, tag = "6")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_damage: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_damage_mitigated: Option<u32>,
    #[prost(uint32, optional, tag = "8")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) first_damage_time_s: Option<u32>,
    #[prost(uint32, optional, tag = "9")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) objective_id: Option<u32>,
    #[prost(uint32, optional, tag = "10")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team: Option<u32>,
    #[prost(uint32, optional, tag = "11")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_spirit_damage: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct MidBoss {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team_killed: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) team_claimed: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Pause {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) duration_s: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) slot: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct BrawlRound {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) duration_s: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) winning_team: Option<u32>,
}

#[derive(Message, Serialize)]
pub(super) struct Sample {
    #[prost(uint32, optional, tag = "1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_s: Option<u32>,
    #[prost(uint32, optional, tag = "2")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) net_worth: Option<u32>,
    #[prost(uint32, optional, tag = "3")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_player: Option<u32>,
    #[prost(uint32, optional, tag = "4")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_player_orbs: Option<u32>,
    #[prost(uint32, optional, tag = "5")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_lane_creep_orbs: Option<u32>,
    #[prost(uint32, optional, tag = "6")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_neutral_creep_orbs: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_boss: Option<u32>,
    #[prost(uint32, optional, tag = "8")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_boss_orb: Option<u32>,
    #[prost(uint32, optional, tag = "9")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_treasure: Option<u32>,
    #[prost(uint32, optional, tag = "10")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_denied: Option<u32>,
    #[prost(uint32, optional, tag = "11")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_death_loss: Option<u32>,
    #[prost(uint32, optional, tag = "12")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_lane_creep: Option<u32>,
    #[prost(uint32, optional, tag = "13")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) gold_neutral_creep: Option<u32>,
    #[prost(uint32, optional, tag = "14")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) kills: Option<u32>,
    #[prost(uint32, optional, tag = "15")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deaths: Option<u32>,
    #[prost(uint32, optional, tag = "16")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) assists: Option<u32>,
    #[prost(uint32, optional, tag = "17")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) creep_kills: Option<u32>,
    #[prost(uint32, optional, tag = "18")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) neutral_kills: Option<u32>,
    #[prost(uint32, optional, tag = "19")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) possible_creeps: Option<u32>,
    #[prost(uint32, optional, tag = "20")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) creep_damage: Option<u32>,
    #[prost(uint32, optional, tag = "21")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_damage: Option<u32>,
    #[prost(uint32, optional, tag = "22")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) neutral_damage: Option<u32>,
    #[prost(uint32, optional, tag = "23")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) boss_damage: Option<u32>,
    #[prost(uint32, optional, tag = "24")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) denies: Option<u32>,
    #[prost(uint32, optional, tag = "25")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_healing: Option<u32>,
    #[prost(uint32, optional, tag = "26")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ability_points: Option<u32>,
    #[prost(uint32, optional, tag = "27")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) self_healing: Option<u32>,
    #[prost(uint32, optional, tag = "28")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hero_damage_taken: Option<u32>,
    #[prost(uint32, optional, tag = "29")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) max_health: Option<u32>,
    #[prost(uint32, optional, tag = "30")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) weapon_power: Option<u32>,
    #[prost(uint32, optional, tag = "31")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) tech_power: Option<u32>,
    #[prost(uint32, optional, tag = "32")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) shots_hit: Option<u32>,
    #[prost(uint32, optional, tag = "33")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) shots_missed: Option<u32>,
    #[prost(uint32, optional, tag = "34")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) damage_absorbed: Option<u32>,
    #[prost(uint32, optional, tag = "35")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) absorption_provided: Option<u32>,
    #[prost(uint32, optional, tag = "36")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hero_bullets_hit: Option<u32>,
    #[prost(uint32, optional, tag = "37")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hero_bullets_hit_crit: Option<u32>,
    #[prost(uint32, optional, tag = "38")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) heal_prevented: Option<u32>,
    #[prost(uint32, optional, tag = "39")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) heal_lost: Option<u32>,
    #[prost(uint32, optional, tag = "42")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) damage_mitigated: Option<u32>,
    #[prost(uint32, optional, tag = "43")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) level: Option<u32>,
    #[prost(uint32, optional, tag = "44")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) player_barriering: Option<u32>,
    #[prost(uint32, optional, tag = "45")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ally_healing: Option<u32>,
    #[prost(uint32, optional, tag = "46")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) teammate_barriering: Option<u32>,
    #[prost(uint32, optional, tag = "47")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) self_damage: Option<u32>,
    #[prost(uint32, optional, tag = "48")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) bullet_kills: Option<u32>,
    #[prost(uint32, optional, tag = "49")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) melee_kills: Option<u32>,
    #[prost(uint32, optional, tag = "50")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ability_kills: Option<u32>,
    #[prost(uint32, optional, tag = "51")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) headshot_kills: Option<u32>,
}

// Signature ability IDs from Deadlock's scripts/heroes.vdata.
const SIGNATURE_ABILITIES: &[u32] = &[
    11154161, 12456023, 18921423, 21628267, 39238805, 58655583, 103496908, 109766091, 147493976,
    191022746, 193508101, 201562678, 208809857, 218284420, 228680142, 249410288, 267712790,
    289749826, 299875845, 309803113, 347080770, 348689004, 363299194, 371372145, 374042410,
    397010810, 421275722, 451176394, 463497510, 488392205, 491391007, 492030745, 494112189,
    509856396, 512733154, 515791019, 519124136, 536278136, 537527508, 539192269, 548943648,
    599532073, 604448162, 620778714, 629925354, 639385332, 645773760, 682591488, 683490631,
    690412829, 715325746, 715762406, 725153709, 731943444, 775377419, 808611817, 836615329,
    911307831, 916959628, 938149308, 957095276, 983726794, 1009029159, 1011349580, 1020817390,
    1026127931, 1033019133, 1048488396, 1065103387, 1074714947, 1080948381, 1087935946, 1101238302,
    1105433407, 1128670012, 1142270357, 1157620447, 1168182161, 1233782561, 1235098866, 1247583368,
    1254152082, 1264175662, 1282689113, 1288133032, 1307289689, 1336069669, 1366719170, 1385849824,
    1389230689, 1418303954, 1420202211, 1426567660, 1451730046, 1454278799, 1458044103, 1469918191,
    1472593493, 1531378655, 1537272748, 1568845221, 1584495732, 1593133799, 1594727071, 1613872264,
    1627989937, 1656913918, 1703045691, 1719512318, 1725685134, 1764146857, 1773588524, 1777250969,
    1792773251, 1796564033, 1815345037, 1831181190, 1835738020, 1841661392, 1841901343, 1842576017,
    1851171544, 1898352041, 1904698842, 1914797280, 1917840730, 1928108461, 1950738949, 1963397252,
    1976701714, 1999680326, 2001589780, 2003165630, 2006773718, 2031714424, 2043074967, 2046089634,
    2048438176, 2054144742, 2061574352, 2082403219, 2086284285, 2142213586, 2142734020, 2153275594,
    2221949202, 2240607294, 2291061733, 2322200384, 2351041382, 2366960452, 2396527575, 2398133749,
    2406758797, 2414191464, 2424652896, 2460791803, 2489807574, 2510227556, 2516700978, 2521902222,
    2561043068, 2563620507, 2566573207, 2590796390, 2603013853, 2604653402, 2619369142, 2627122290,
    2656490109, 2670099061, 2674556961, 2675680636, 2702908623, 2717130900, 2732213553, 2751689917,
    2799906778, 2800600819, 2824119765, 2824729668, 2833514487, 2876116869, 2917891787, 2918874166,
    2935955509, 2948410412, 2949458312, 2954330093, 2981692841, 2984400727, 3002308408, 3054993162,
    3089858203, 3120550633, 3122124161, 3133377790, 3156905386, 3190606822, 3214055642, 3219375905,
    3230530872, 3232290270, 3242902780, 3247040238, 3248109871, 3255651252, 3296031213, 3319782965,
    3322902852, 3338528319, 3360792911, 3379486147, 3389503777, 3422822440, 3426178920, 3427093887,
    3428732129, 3433393074, 3440874880, 3443575800, 3449758496, 3452399392, 3493884851, 3503044146,
    3516947824, 3553292912, 3561817145, 3577477084, 3612874202, 3621314027, 3632058121, 3642273386,
    3673718559, 3681399397, 3692321247, 3727084744, 3733594387, 3747867012, 3760705623, 3762861984,
    3788152387, 3793541808, 3803152704, 3819597066, 3826390464, 3832675871, 3875361929, 3908497730,
    3923533266, 3983754897, 4011110259, 4072270083, 4081662205, 4110547059, 4111222521, 4131517918,
    4147641675, 4179229681, 4180486641, 4182904284, 4197612718, 4206531918, 4210991587, 4260284622,
];

fn validated(mut game: Game, expected: u64) -> Option<Game> {
    if game.outcome == Some(2) {
        game.winning_team = None;
    }
    let mut accounts = HashSet::new();
    let mut teams = [false; 2];
    if expected == 0
        || game.match_id != expected
        || game.start_time == 0
        || game.duration_s == 0
        || game.duration_s > 86400
        || !(2..=24).contains(&game.players.len())
        || game.winning_team.is_some_and(|t| t > 1)
    {
        return None;
    }
    for p in &game.players {
        if p.hero_id == 0
            || (p.account_id != 0 && !accounts.insert(p.account_id))
            || [p.kills, p.deaths, p.assists, p.net_worth].contains(&None)
        {
            return None;
        }
        *teams.get_mut(p.team? as usize)? = true;
    }
    (teams == [true, true] && !accounts.is_empty()).then_some(game)
}

pub(super) fn decode_details(bytes: &[u8], expected: u64) -> Option<Game> {
    validated(Details::decode(bytes).ok()?.info?, expected)
}

pub(super) fn decode_envelope(bytes: &[u8], expected: u64) -> Option<Game> {
    let envelope = Envelope::decode(bytes).ok()?;
    if envelope.version != 1 || envelope.match_id.is_some_and(|id| id != expected) {
        return None;
    }
    validated(envelope.details?.info?, expected)
}

fn clean(mut value: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.retain(|_, v| !v.is_null());
    }
    value
}

fn put_rows<T: Serialize>(object: &mut Value, field: &str, rows: impl Iterator<Item = T>) {
    let rows: Vec<_> = rows.map(|row| json!(row)).collect();
    if !rows.is_empty() {
        object[field] = Value::Array(rows);
    }
}

fn ability_upgrade(item: &Item) -> Option<Value> {
    let level = match item.upgrade_info? >> 16 {
        1 => 0,
        3 => 1,
        7 => 2,
        15 => 3,
        _ => return None,
    };
    SIGNATURE_ABILITIES.binary_search(&item.item_id).ok()?;
    Some(json!({"ability_id":item.item_id, "time_s":item.time_s?, "level":level}))
}

fn player_details(player: &Player, last: Option<&Sample>) -> Value {
    let mut details = last.map_or_else(|| json!({}), |s| json!(s));
    let object = details.as_object_mut().unwrap();
    object.remove("time_s");
    // The final scoreboard may differ from the last timed sample.
    for (key, value) in [
        ("level", player.level),
        ("assigned_lane", player.assigned_lane),
        ("mvp_rank", player.mvp_rank),
        ("ability_points", player.ability_points),
        ("kills", player.kills),
        ("deaths", player.deaths),
        ("assists", player.assists),
        ("net_worth", player.net_worth),
        ("denies", player.denies),
    ] {
        if let Some(value) = value {
            object.insert(key.into(), value.into());
        }
    }
    put_rows(
        &mut details,
        "stats",
        player
            .samples
            .iter()
            .filter(|s| s.time_s.is_some())
            .take(512),
    );
    put_rows(
        &mut details,
        "items",
        player.items.iter().filter(|i| i.item_id != 0).take(512),
    );
    let counters = player
        .abilities
        .iter()
        .filter(|a| a.ability_id != 0)
        .map(|a| json!(a));
    let abilities: Vec<_> = counters
        .chain(player.items.iter().filter_map(ability_upgrade))
        .take(256)
        .collect();
    if !abilities.is_empty() {
        details["abilities"] = Value::Array(abilities);
    }
    details
}

fn match_details(game: &Game) -> Value {
    let mut details = clean(json!({"game_mode_version":game.game_mode_version,
        "ranked_type":game.ranked_type, "rank_interval":game.rank_interval}));
    put_rows(
        &mut details,
        "objectives",
        game.objectives
            .iter()
            .filter(|o| o.time_s.is_some())
            .take(512),
    );
    put_rows(
        &mut details,
        "mid_boss",
        game.mid_boss
            .iter()
            .filter(|o| o.time_s.is_some())
            .take(128),
    );
    put_rows(
        &mut details,
        "match_pauses",
        game.match_pauses
            .iter()
            .filter(|p| p.time_s.is_some())
            .take(128),
    );
    if !game.match_pauses.is_empty() {
        if let Some(total) = game
            .match_pauses
            .iter()
            .try_fold(0u32, |sum, p| sum.checked_add(p.duration_s?))
        {
            details["game_paused_s"] = total.into();
        }
    }
    let rounds: Vec<_> = game
        .street_brawl_rounds
        .iter()
        .take(32)
        .enumerate()
        .map(|(i, r)| {
            let mut value = json!(r);
            value["round"] = (i + 1).into();
            value
        })
        .collect();
    if !rounds.is_empty() {
        details["street_brawl_rounds"] = Value::Array(rounds);
    }
    let scores: Vec<_> = game
        .team_scores
        .iter()
        .take(2)
        .enumerate()
        .map(|(team, score)| json!({"time_s":game.duration_s,"team":team,"score":score}))
        .collect();
    if !scores.is_empty() {
        details["team_scores"] = Value::Array(scores);
    }
    details
}

impl Game {
    pub(super) fn mode(&self) -> Option<&'static str> {
        if self.bot_difficulty != 0
            || self.not_scored
            || !matches!(self.outcome.unwrap_or(0), 0 | 2)
            || self.players.iter().any(|p| p.account_id == 0)
        {
            return None;
        }
        match (self.game_mode, self.queue_mode) {
            (_, 7 | 8 | 9) => Some("standard"),
            (_, 1) if self.game_mode != 4 => Some("standard"),
            (_, 4) if self.game_mode != 4 => Some("ranked"),
            (4, 1 | 4) => Some("street_brawl"),
            _ => None,
        }
    }
    pub(super) fn report(&self, account: u32, stats_only: bool) -> Option<Value> {
        if !self
            .players
            .iter()
            .any(|p| p.account_id == account && account != 0)
        {
            return None;
        }
        let mut players = vec![];
        for p in &self.players {
            if p.account_id == 0 || stats_only && p.account_id != account {
                continue;
            }
            let last = p
                .samples
                .iter()
                .rev()
                .find(|s| s.time_s == Some(self.duration_s));
            let mut row = clean(json!({
                "account_id":p.account_id, "team":p.team, "hero_id":p.hero_id,
                "kills":p.kills, "deaths":p.deaths, "assists":p.assists,
                "net_worth":p.net_worth, "last_hits":p.last_hits, "denies":p.denies,
                "hero_damage":last.and_then(|s| s.player_damage),
                "objective_damage":last.and_then(|s| s.boss_damage), "healing":last.and_then(|s| s.player_healing),
                "won":self.winning_team.filter(|_| self.outcome.unwrap_or(0)==0).map(|winner| Some(winner)==p.team),
            }));
            if !stats_only {
                if let Some(slot) = p.slot {
                    row["slot"] = slot.into();
                }
                if let Some(badge) = p.rank.as_ref().and_then(|r| r.badge) {
                    row["rank_badge"] = badge.into();
                }
                row["samples"] = p.samples.iter().filter(|s|s.time_s.is_some()).take(512).map(|s|clean(json!({
                    "time_s":s.time_s,"net_worth":s.net_worth,"hero_damage":s.player_damage,"objective_damage":s.boss_damage
                }))).collect();
                row["deaths_timeline"] = p
                    .deaths_timeline
                    .iter()
                    .filter(|d| d.time_s.is_some())
                    .take(256)
                    .map(|d| json!(d))
                    .collect();
                row["details"] = player_details(p, last);
            }
            players.push(row);
        }
        let mut game = clean(json!({
            "match_id":self.match_id,"start_time":self.start_time,"mode":self.mode()?,
            "duration_s":self.duration_s,"winning_team":self.winning_team,"players":players,
        }));
        if !stats_only {
            let obj = game.as_object_mut()?;
            obj.extend(clean(json!({"game_mode": self.game_mode,"queue_mode":self.queue_mode,
                "outcome":self.outcome,"team0_badge":self.team0_badge,"team1_badge":self.team1_badge,
                "partial":false,"details":match_details(self)})).as_object()?.clone());
        }
        Some(game)
    }
}
