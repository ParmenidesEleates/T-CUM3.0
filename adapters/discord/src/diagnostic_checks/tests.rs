// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    agenda::Agenda,
    fake::{self, Discord, TestDir, member, role},
    settings::{Greeting, Notice, Settings},
    translate::tests::GUILD,
};
use bot_application::{diagnostics::Check, modules::Modules};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const EVERYONE: &str = "42";
/// Por debajo de quien consulta y del bot.
const LOW: &str = "10";
/// Entre quien consulta y el bot.
const MIDDLE: &str = "11";
/// Por encima de los dos.
const HIGH: &str = "12";
const SENSITIVE: &str = "13";
const MANAGED: &str = "14";
const ACTOR_ROLE: &str = "20";
const BOT_ROLE: &str = "50";

/// Canal donde se escribió el comando.
const HERE: ChannelId = ChannelId::new(102);
const OTHER: ChannelId = ChannelId::new(200);

const SERVER: &str = "/guilds/42";
const BOT: &str = "/guilds/42/members/101";
const ACTOR: &str = "/guilds/42/members/104";

const WRITE: Permissions = Permissions::VIEW_CHANNEL.union(Permissions::SEND_MESSAGES);

/// Lo que responde el Discord simulado. De fábrica no hay ningún problema.
#[derive(Clone)]
struct World {
    everyone: Permissions,
    actor: Permissions,
    bot: Permissions,
    owner: &'static str,
    overwrites: Value,
    /// Respuestas que reemplazan a las normales.
    replaced: Vec<(String, u16, Value)>,
    slow: Option<String>,
}

impl Default for World {
    fn default() -> Self {
        Self {
            everyone: Permissions::VIEW_CHANNEL,
            actor: Permissions::all() - Permissions::ADMINISTRATOR,
            bot: Permissions::all() - Permissions::ADMINISTRATOR,
            owner: "1",
            overwrites: json!([]),
            replaced: Vec::new(),
            slow: None,
        }
    }
}

impl World {
    fn replace(mut self, path: impl Into<String>, status: u16, body: Value) -> Self {
        self.replaced.push((path.into(), status, body));
        self
    }

    fn denying(mut self, role: &str, permissions: Permissions) -> Self {
        let deny = permissions.bits().to_string();
        self.overwrites = json!([{"id": role, "type": 0, "allow": "0", "deny": deny}]);
        self
    }

    fn channel(&self, id: &str) -> Value {
        json!({
            "id": id, "type": 0, "name": "canal", "position": 0, "guild_id": "42",
            "permission_overwrites": self.overwrites
        })
    }

    fn respond(&self, path: &str) -> (u16, Value) {
        if self.slow.as_deref() == Some(path) {
            // Sin esto, la espera retiene el hilo y puede atrasar también el vencimiento del plazo.
            tokio::task::block_in_place(|| std::thread::sleep(Duration::from_millis(1500)));
        }
        if let Some((_, status, body)) = self.replaced.iter().find(|(known, ..)| known == path) {
            return (*status, body.clone());
        }
        match path {
            SERVER => {
                let mut managed = role(MANAGED, 1, 0);
                managed["managed"] = json!(true);
                let mut guild = fake::guild(&[
                    role(EVERYONE, 0, self.everyone.bits()),
                    role(LOW, 1, 0),
                    role(SENSITIVE, 2, Permissions::MANAGE_MESSAGES.bits()),
                    managed,
                    role(ACTOR_ROLE, 4, self.actor.bits()),
                    role(MIDDLE, 5, 0),
                    role(BOT_ROLE, 6, self.bot.bits()),
                    role(HIGH, 7, 0),
                ]);
                guild["owner_id"] = json!(self.owner);
                (200, guild)
            }
            BOT => (200, member("101", BOT_ROLE)),
            ACTOR => (200, member("104", ACTOR_ROLE)),
            _ => match path.strip_prefix("/channels/") {
                Some(id) => (200, self.channel(id)),
                None => (500, json!({})),
            },
        }
    }
}

fn failure(code: i32) -> Value {
    json!({"message": "x", "code": code})
}

/// Discord simulado y las consultas que recibió, en orden.
struct Bench {
    discord: Discord,
    queries: Arc<Mutex<Vec<String>>>,
}

impl Bench {
    async fn new(world: World) -> Self {
        let queries = Arc::new(Mutex::new(Vec::new()));
        let log = queries.clone();
        let discord = Discord::start(move |_, path| {
            log.lock().unwrap().push(path.to_owned());
            world.respond(path)
        })
        .await;
        Self { discord, queries }
    }

    /// Comprueba además que no se haya modificado nada.
    fn queries(&self) -> Vec<String> {
        assert_eq!(self.discord.changes(), Vec::<String>::new());
        std::mem::take(&mut self.queries.lock().unwrap())
    }
}

/// Canales resueltos: 200 a 202 visibles, 203 sin permiso, 204 con administración, 205 sin el dato,
/// 206 un hilo de 200 y 207 un hilo privado de 200.
fn command() -> CommandInteraction {
    let view = Permissions::VIEW_CHANNEL.bits().to_string();
    let admin = Permissions::ADMINISTRATOR.bits().to_string();
    let channel = |id: &str, kind: u8, permissions: &str| json!({"id": id, "type": kind, "name": "canal", "permissions": permissions});
    let mut channels = json!({
        "200": channel("200", 0, &view), "201": channel("201", 0, &view),
        "202": channel("202", 2, &view), "203": channel("203", 0, "2048"),
        "204": channel("204", 0, &admin), "205": channel("205", 0, "0"),
        "206": channel("206", 11, &view), "207": channel("207", 12, &view)
    });
    channels["205"]
        .as_object_mut()
        .unwrap()
        .remove("permissions");
    channels["206"]["parent_id"] = json!("200");
    channels["207"]["parent_id"] = json!("200");
    let ids = [
        EVERYONE, LOW, MIDDLE, HIGH, SENSITIVE, MANAGED, ACTOR_ROLE, BOT_ROLE, "99",
    ];
    let roles: serde_json::Map<String, Value> = ids
        .iter()
        .map(|id| ((*id).to_owned(), role(id, 1, 0)))
        .collect();
    fake::command(
        "diagnostico",
        json!([]),
        json!({"roles": roles, "channels": channels}),
    )
}

fn configured() -> Settings {
    let notice = Some(Notice {
        channel: OTHER,
        text: "Hola".into(),
    });
    Settings {
        modules: Modules::default(),
        reminders: Arc::new(Agenda::default()),
        welcome: notice.clone(),
        farewell: notice,
        auto_role: Some(rid(LOW)),
        birthdays: Some(Greeting {
            channel: OTHER,
            text: "{personas}".into(),
            hour: 9,
            offset: -3,
            greeted: None,
        }),
        antispam: Arc::default(),
        automod: Arc::default(),
    }
}

async fn store_with(settings: Settings) -> (TestDir, Store) {
    let dir = TestDir::new("diagnostico");
    let store = Store::at(Some(&dir), GUILD).unwrap();
    store.change(|current| *current = settings).await.unwrap();
    (dir, store)
}

fn complete(store: &Store) -> Instance<'_> {
    Instance {
        store,
        sees_members: true,
        birthdays: true,
        cases: true,
        history: true,
        grants: Some(0),
    }
}

fn rid(id: &str) -> RoleId {
    RoleId::new(id.parse().unwrap())
}

type Answer = Result<Finding, Rejection>;

/// Revisa con todo configurado y entrega también las consultas.
async fn review(
    world: World,
    feature: Feature,
    channel: Option<u64>,
    role: Option<&str>,
) -> (Answer, Vec<String>) {
    let (_dir, store) = store_with(configured()).await;
    review_with(world, &complete(&store), feature, channel, role).await
}

async fn review_with(
    world: World,
    instance: &Instance<'_>,
    feature: Feature,
    channel: Option<u64>,
    role: Option<&str>,
) -> (Answer, Vec<String>) {
    let bench = Bench::new(world).await;
    let answer = super::feature(
        &bench.discord.http,
        &command(),
        GUILD,
        instance,
        feature,
        channel.map(ChannelId::new),
        role.map(rid),
    )
    .await;
    (answer, bench.queries())
}

fn lists(answer: Answer) -> (Vec<Check>, Vec<Check>) {
    match answer.unwrap().outcome {
        Outcome::Checked {
            problems,
            unverified,
        } => (problems, unverified),
        other => panic!("{other:?}"),
    }
}

async fn problems(world: World, feature: Feature, role: Option<&str>) -> (Vec<Check>, Vec<Check>) {
    lists(review(world, feature, None, role).await.0)
}

const RANKS: [Check; 2] = [Check::BotRank, Check::ActorRank];

#[tokio::test]
async fn a_healthy_function_has_no_problems_and_asks_only_what_it_needs() {
    use Feature::*;
    for feature in Feature::ALL {
        let chosen = (feature == RolePanel).then_some(LOW);
        let (answer, queries) = review(World::default(), feature, None, chosen).await;
        let finding = answer.unwrap();
        let person = matches!(feature, Timeout | Kick | Ban);
        let unverified = if person { RANKS.to_vec() } else { Vec::new() };
        let outcome = Outcome::Checked {
            problems: Vec::new(),
            unverified,
        };
        let channel = match feature {
            AutoRole | Timeout | Kick | Ban => None,
            Welcome | Farewell | Birthdays => Some(OTHER),
            _ => Some(HERE),
        };
        let role = matches!(feature, RolePanel | AutoRole).then(|| rid(LOW));
        let expected = Finding {
            feature,
            outcome,
            missing: Permissions::empty(),
            channel,
            role,
        };
        assert_eq!(finding, expected);
        // Quien consulta va siempre al final.
        let place = channel.map(|id| format!("/channels/{id}"));
        let mut wanted = vec![SERVER.to_owned(), BOT.to_owned()];
        wanted.extend(place);
        wanted.push(ACTOR.to_owned());
        assert_eq!(queries, wanted, "{feature:?}");
    }
}

#[tokio::test]
async fn unusable_resources_are_rejected_before_any_query() {
    for id in [999, 203, 205] {
        let (answer, queries) = review(World::default(), Feature::Poll, Some(id), None).await;
        assert_eq!(answer, Err(Rejection::Channel), "{id}");
        assert!(queries.is_empty());
        let bench = Bench::new(World::default()).await;
        let id = Some(ChannelId::new(id));
        let answer = channel(&bench.discord.http, &command(), GUILD, id).await;
        assert_eq!(answer, Err(Rejection::Channel));
        assert!(bench.queries().is_empty());
    }
    let (answer, queries) = review(World::default(), Feature::RolePanel, None, Some("77")).await;
    assert_eq!(answer, Err(Rejection::Role));
    assert!(queries.is_empty());
    // También si la función no usa el dato.
    let (answer, queries) = review(World::default(), Feature::Kick, Some(999), None).await;
    assert_eq!((answer, queries.len()), (Err(Rejection::Channel), 0));
    // La administración alcanza para ver el canal.
    let (answer, _) = review(World::default(), Feature::Poll, Some(204), None).await;
    assert_eq!(answer.unwrap().channel, Some(ChannelId::new(204)));
}

#[tokio::test]
async fn a_resource_that_disappears_gets_the_same_answer() {
    let gone = World::default().replace("/channels/200", 404, failure(10003));
    let mut foreign = World::default().channel("200");
    foreign["guild_id"] = json!("43");
    let foreign = World::default().replace("/channels/200", 200, foreign);
    let hidden = World::default().denying(ACTOR_ROLE, Permissions::VIEW_CHANNEL);
    for world in [gone, foreign, hidden] {
        let (answer, queries) = review(world.clone(), Feature::Poll, Some(200), None).await;
        assert_eq!((answer, queries.len()), (Err(Rejection::Channel), 4));
        let bench = Bench::new(world).await;
        let answer = channel(&bench.discord.http, &command(), GUILD, Some(OTHER)).await;
        assert_eq!(answer, Err(Rejection::Channel));
    }
    // El rol 99 estaba en el pedido, pero ya no en el servidor.
    let (answer, _) = review(World::default(), Feature::RolePanel, None, Some("99")).await;
    assert_eq!(answer, Err(Rejection::Role));
}

#[tokio::test]
async fn losing_access_during_the_review_reveals_nothing() {
    // El pedido llegó autorizado. Al consultar, el rol ya no está o perdió el permiso.
    let removed = World::default().replace(ACTOR, 200, member("104", LOW));
    let weaker = World {
        actor: Permissions::all() - Permissions::ADMINISTRATOR - Permissions::MANAGE_GUILD,
        ..World::default()
    };
    let mut silenced = member("104", ACTOR_ROLE);
    silenced["communication_disabled_until"] = json!("2999-01-01T00:00:00Z");
    let silenced = World::default().replace(ACTOR, 200, silenced);
    for world in [removed, weaker, silenced] {
        // Otros problemas no cambian la respuesta.
        let world = world.replace("/channels/102", 404, failure(10003));
        let (answer, _) = review(world.clone(), Feature::Poll, None, None).await;
        assert_eq!(answer, Err(Rejection::Access));
        let bench = Bench::new(world).await;
        let answer = channel(&bench.discord.http, &command(), GUILD, None).await;
        assert_eq!(answer, Err(Rejection::Access));
    }
}

#[tokio::test]
async fn an_unconfirmed_person_reveals_nothing() {
    let mut unknown_role = member("104", ACTOR_ROLE);
    unknown_role["roles"] = json!([ACTOR_ROLE, "98"]);
    for (path, status, body, count) in [
        (ACTOR, 500, json!({}), 4),
        (ACTOR, 403, failure(50001), 4),
        (ACTOR, 429, json!({}), 4),
        (ACTOR, 200, json!({}), 4),
        (ACTOR, 200, member("105", ACTOR_ROLE), 4),
        (ACTOR, 200, unknown_role, 4),
        // Sin el servidor no se pueden calcular los permisos de nadie.
        (SERVER, 500, json!({}), 1),
        (SERVER, 200, json!({"id": "42"}), 1),
    ] {
        let world = World::default().replace(path, status, body);
        let (answer, queries) = review(world.clone(), Feature::Poll, None, None).await;
        assert_eq!(answer, Err(Rejection::Unconfirmed), "{path} {status}");
        assert_eq!(queries.len(), count);
        let bench = Bench::new(world).await;
        let answer = channel(&bench.discord.http, &command(), GUILD, None).await;
        assert_eq!(answer, Err(Rejection::Unconfirmed));
    }
}

#[tokio::test]
async fn a_person_without_the_permission_does_not_learn_other_problems() {
    let world = World {
        actor: WRITE | Permissions::MANAGE_GUILD,
        bot: Permissions::empty(),
        everyone: Permissions::empty(),
        ..World::default()
    };
    let mut settings = configured();
    settings.modules.set(Module::Roles, false);
    settings.modules.set(Module::Moderation, false);
    let (_dir, store) = store_with(settings).await;
    use Feature::*;
    for feature in [RolePanel, AutoRole, Purge, AntiSpam, Timeout, Kick, Ban] {
        let role = matches!(feature, RolePanel | AutoRole).then_some(HIGH);
        let instance = complete(&store);
        let (answer, _) = review_with(world.clone(), &instance, feature, Some(200), role).await;
        let blank = Finding {
            feature,
            outcome: Outcome::Forbidden,
            missing: Permissions::empty(),
            channel: None,
            role: None,
        };
        assert_eq!(answer, Ok(blank));
    }
}

#[tokio::test]
async fn a_channel_permission_counts_where_the_command_is_used() {
    let world = World {
        actor: Permissions::MANAGE_GUILD,
        ..World::default()
    };
    let allow = Permissions::MANAGE_MESSAGES.bits().to_string();
    let allowed = World {
        overwrites: json!([{"id": ACTOR_ROLE, "type": 0, "allow": allow, "deny": "0"}]),
        ..world
    };
    assert_eq!(
        problems(allowed, Feature::Purge, None).await,
        (vec![], vec![])
    );
    let denied = World::default().denying(ACTOR_ROLE, Permissions::MANAGE_MESSAGES);
    let (answer, _) = review(denied, Feature::Purge, None, None).await;
    assert_eq!(answer.unwrap().outcome, Outcome::Forbidden);
}

#[tokio::test]
async fn a_paused_module_is_a_problem_and_not_a_missing_permission() {
    use Feature::*;
    for (module, features) in [
        (Module::Roles, vec![RolePanel, AutoRole]),
        (Module::Notices, vec![Welcome, Farewell]),
        (Module::Reminders, vec![Reminder]),
        (Module::Polls, vec![Poll]),
        (Module::Draws, vec![Raffle]),
        (
            Module::Moderation,
            vec![Purge, AntiSpam, Timeout, Kick, Ban],
        ),
    ] {
        let mut settings = configured();
        settings.modules.set(module, false);
        let (_dir, store) = store_with(settings).await;
        for feature in Feature::ALL {
            let (answer, _) =
                review_with(World::default(), &complete(&store), feature, None, None).await;
            let expected = if features.contains(&feature) {
                vec![Check::Active]
            } else {
                vec![]
            };
            assert_eq!(lists(answer).0, expected, "{feature:?}");
        }
    }
}

#[tokio::test]
async fn each_function_names_its_missing_dependency() {
    use Feature::*;
    let (_dir, saving) = store_with(configured()).await;
    let fixed = Store::fixed(configured());
    for (store, sees_members, birthdays, affected) in [
        (&saving, false, true, vec![AutoRole, Welcome, Farewell]),
        (&saving, true, false, vec![Birthdays]),
        (
            &fixed,
            true,
            true,
            vec![AutoRole, Welcome, Farewell, Birthdays, Reminder],
        ),
    ] {
        let instance = Instance {
            store,
            sees_members,
            birthdays,
            cases: true,
            history: true,
            grants: None,
        };
        for feature in Feature::ALL {
            let (answer, _) = review_with(World::default(), &instance, feature, None, None).await;
            let expected = if affected.contains(&feature) {
                vec![Check::Dependency]
            } else {
                vec![]
            };
            assert_eq!(lists(answer).0, expected, "{feature:?}");
        }
    }
}

#[tokio::test]
async fn an_unconfigured_function_skips_the_channel_and_the_role() {
    let (_dir, store) = store_with(Settings::default()).await;
    use Feature::*;
    for feature in [Welcome, Farewell, Birthdays, AutoRole] {
        let instance = complete(&store);
        let (answer, queries) = review_with(World::default(), &instance, feature, None, None).await;
        let finding = answer.clone().unwrap();
        assert_eq!((finding.channel, finding.role), (None, None));
        assert_eq!(lists(answer), (vec![Check::Configured], vec![]));
        assert_eq!(queries, [SERVER, BOT, ACTOR]);
    }
    // Se puede probar un canal antes de configurarlo.
    let world = World::default().denying(BOT_ROLE, Permissions::SEND_MESSAGES);
    let (answer, _) = review_with(world, &complete(&store), Welcome, Some(201), None).await;
    let finding = answer.clone().unwrap();
    assert_eq!(finding.channel, Some(ChannelId::new(201)));
    assert_eq!(finding.missing, Permissions::SEND_MESSAGES);
    assert_eq!(lists(answer).0, [Check::Configured, Check::BotPermission]);
}

#[tokio::test]
async fn a_saved_resource_that_no_longer_exists_is_not_configured() {
    let mut foreign = World::default().channel("200");
    foreign["guild_id"] = json!("43");
    for (status, body) in [(404, failure(10003)), (200, foreign)] {
        let world = World::default().replace("/channels/200", status, body);
        let (answer, _) = review(world, Feature::Welcome, None, None).await;
        assert_eq!(answer.as_ref().unwrap().channel, None);
        assert_eq!(lists(answer), (vec![Check::Configured], vec![]));
    }
    let mut settings = configured();
    settings.auto_role = Some(rid("99"));
    let (_dir, store) = store_with(settings).await;
    let instance = complete(&store);
    let (answer, _) = review_with(World::default(), &instance, Feature::AutoRole, None, None).await;
    assert_eq!(answer.as_ref().unwrap().role, None);
    assert_eq!(lists(answer), (vec![Check::Configured], vec![]));
}

#[tokio::test]
async fn a_failed_query_is_not_a_denied_permission() {
    let unread = vec![Check::ChannelVisible, Check::BotPermission];
    let mut no_guild = World::default().channel("102");
    no_guild.as_object_mut().unwrap().remove("guild_id");
    let mut no_overwrites = World::default().channel("102");
    no_overwrites
        .as_object_mut()
        .unwrap()
        .remove("permission_overwrites");
    for (status, body) in [
        (500, json!({})),
        (429, json!({})),
        // Un 404 con otro código no dice nada sobre el canal.
        (404, failure(0)),
        (200, json!({})),
        (200, no_guild),
        (200, no_overwrites),
        (200, World::default().channel("555")),
    ] {
        let world = World::default().replace("/channels/102", status, body);
        let (answer, queries) = review(world, Feature::Poll, None, None).await;
        let finding = answer.clone().unwrap();
        assert_eq!(finding.missing, Permissions::empty());
        assert_eq!(finding.channel, Some(HERE));
        assert_eq!(lists(answer), (vec![], unread.clone()), "{status}");
        assert_eq!(queries.len(), 4);
    }
    // Sin los datos del bot tampoco se conoce su jerarquía.
    let mut unknown_role = member("101", BOT_ROLE);
    unknown_role["roles"] = json!([BOT_ROLE, "98"]);
    for (status, body) in [
        (500, json!({})),
        (404, failure(10007)),
        (200, json!({})),
        (200, unknown_role),
    ] {
        let world = World::default().replace(BOT, status, body);
        let found = problems(world, Feature::RolePanel, Some(LOW)).await;
        let unverified = vec![Check::ChannelVisible, Check::BotPermission, Check::BotRank];
        assert_eq!(found, (vec![], unverified));
    }
}

#[tokio::test]
async fn a_forbidden_channel_is_not_visible() {
    let world = World {
        bot: WRITE,
        ..World::default()
    };
    let world = world.replace("/channels/102", 403, failure(50001));
    let (answer, _) = review(world, Feature::RolePanel, None, Some(LOW)).await;
    // Solo queda confirmado el permiso que no depende del canal.
    assert_eq!(answer.as_ref().unwrap().missing, Permissions::MANAGE_ROLES);
    assert_eq!(
        lists(answer),
        (vec![Check::ChannelVisible, Check::BotPermission], vec![])
    );
    let world = World::default().replace("/channels/102", 403, failure(50001));
    let (answer, _) = review(world, Feature::Poll, None, None).await;
    assert_eq!(answer.as_ref().unwrap().missing, Permissions::empty());
    assert_eq!(
        lists(answer),
        (vec![Check::ChannelVisible], vec![Check::BotPermission])
    );
}

#[tokio::test]
async fn each_function_needs_exactly_its_permissions() {
    use Feature::*;
    for (feature, needed) in [
        (RolePanel, WRITE | Permissions::MANAGE_ROLES),
        (AutoRole, Permissions::MANAGE_ROLES),
        (Welcome, WRITE),
        (Farewell, WRITE),
        (Birthdays, WRITE),
        (Reminder, WRITE),
        (Poll, WRITE | Permissions::SEND_POLLS),
        (Raffle, WRITE),
        (
            Purge,
            Permissions::VIEW_CHANNEL
                | Permissions::READ_MESSAGE_HISTORY
                | Permissions::MANAGE_MESSAGES,
        ),
        (
            AntiSpam,
            Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES,
        ),
        (Timeout, Permissions::MODERATE_MEMBERS),
        (Kick, Permissions::KICK_MEMBERS),
        (Ban, Permissions::BAN_MEMBERS),
    ] {
        let chosen = (feature == RolePanel).then_some(LOW);
        let bare = World {
            everyone: Permissions::empty(),
            bot: Permissions::empty(),
            ..World::default()
        };
        let finding = review(bare.clone(), feature, None, chosen).await.0.unwrap();
        assert_eq!(finding.missing, needed, "{feature:?}");
        let exact = World {
            bot: needed,
            ..bare
        };
        let answer = review(exact, feature, None, chosen).await.0;
        assert_eq!(answer.as_ref().unwrap().missing, Permissions::empty());
        assert_eq!(lists(answer).0, [], "{feature:?}");
    }
}

#[tokio::test]
async fn permissions_do_not_work_in_a_channel_the_bot_cannot_see() {
    let world = World::default().denying(BOT_ROLE, Permissions::VIEW_CHANNEL);
    let (answer, _) = review(world.clone(), Feature::Poll, None, None).await;
    // Los demás están otorgados: alcanza con dar acceso al canal.
    assert_eq!(answer.as_ref().unwrap().missing, Permissions::VIEW_CHANNEL);
    assert_eq!(
        lists(answer).0,
        [Check::ChannelVisible, Check::BotPermission]
    );
    let bench = Bench::new(world).await;
    let found = channel(&bench.discord.http, &command(), GUILD, None).await;
    let expected = ChannelFinding {
        channel: HERE,
        visible: Fact::No,
        granted: Some(Permissions::empty()),
    };
    assert_eq!(found, Ok(expected));
}

#[tokio::test]
async fn a_role_permission_is_not_replaced_by_a_channel_one() {
    // Asignar roles exige el permiso en el servidor, no solo en el canal.
    let allow = Permissions::MANAGE_ROLES.bits().to_string();
    let world = World {
        bot: WRITE,
        overwrites: json!([{"id": BOT_ROLE, "type": 0, "allow": allow, "deny": "0"}]),
        ..World::default()
    };
    let (answer, _) = review(world, Feature::RolePanel, None, Some(LOW)).await;
    assert_eq!(answer.unwrap().missing, Permissions::MANAGE_ROLES);
}

#[tokio::test]
async fn administrators_and_the_owner_have_every_permission() {
    let everything = Permissions::all();
    let denied = World::default().denying(EVERYONE, everything);
    let admin = World {
        actor: Permissions::ADMINISTRATOR,
        bot: Permissions::ADMINISTRATOR,
        ..denied.clone()
    };
    let owner = World {
        actor: Permissions::empty(),
        bot: Permissions::ADMINISTRATOR,
        owner: "104",
        ..denied
    };
    for world in [admin, owner] {
        for feature in Feature::ALL {
            let answer = review(world.clone(), feature, None, None).await.0;
            assert_eq!(lists(answer).0, [], "{feature:?}");
        }
    }
}

#[tokio::test]
async fn a_silenced_bot_cannot_act() {
    let mut bot = member("101", BOT_ROLE);
    bot["communication_disabled_until"] = json!("2999-01-01T00:00:00Z");
    let world = World::default().replace(BOT, 200, bot.clone());
    let finding = review(world, Feature::Poll, None, None).await.0.unwrap();
    assert_eq!(
        finding.missing,
        Permissions::SEND_MESSAGES | Permissions::SEND_POLLS
    );
    // Un silencio vencido no cuenta.
    bot["communication_disabled_until"] = json!("2020-01-01T00:00:00Z");
    let world = World::default().replace(BOT, 200, bot);
    assert_eq!(problems(world, Feature::Poll, None).await, (vec![], vec![]));
}

#[tokio::test]
async fn roles_must_be_strictly_below_the_bot_and_the_person() {
    use Check::*;
    for feature in [Feature::RolePanel, Feature::AutoRole] {
        for (role, expected) in [
            (LOW, vec![]),
            (ACTOR_ROLE, vec![RoleAllowed, ActorRank]),
            (MIDDLE, vec![ActorRank]),
            (BOT_ROLE, vec![RoleAllowed, BotRank, ActorRank]),
            (HIGH, vec![BotRank, ActorRank]),
            (SENSITIVE, vec![RoleAllowed]),
            (MANAGED, vec![RoleAllowed]),
            (EVERYONE, vec![RoleAllowed]),
        ] {
            let (answer, _) = review(World::default(), feature, None, Some(role)).await;
            assert_eq!(answer.as_ref().unwrap().role, Some(rid(role)));
            assert_eq!(lists(answer), (expected.clone(), vec![]), "{role}");
            // El dueño no depende de sus roles. El bot sí.
            let owned = World {
                owner: "104",
                ..World::default()
            };
            let expected: Vec<_> = expected.into_iter().filter(|c| *c != ActorRank).collect();
            assert_eq!(
                problems(owned, feature, Some(role)).await,
                (expected, vec![])
            );
        }
    }
}

#[tokio::test]
async fn the_hierarchy_agrees_with_the_one_that_offers_roles() {
    let world = World::default();
    let guild: PartialGuild = serde_json::from_value(world.respond(SERVER).1).unwrap();
    for id in [
        LOW, MIDDLE, HIGH, SENSITIVE, MANAGED, EVERYONE, ACTOR_ROLE, BOT_ROLE,
    ] {
        let actor = (UserId::new(104), &[rid(ACTOR_ROLE)][..]);
        let offered = roles::offerable(&guild, rid(id), actor, &[rid(BOT_ROLE)]).is_ok();
        let (found, unverified) = problems(world.clone(), Feature::RolePanel, Some(id)).await;
        assert_eq!(found.is_empty() && unverified.is_empty(), offered, "{id}");
    }
}

#[tokio::test]
async fn without_a_chosen_role_or_person_the_hierarchy_is_unknown() {
    let unknown = vec![Check::RoleAllowed, Check::BotRank, Check::ActorRank];
    let found = problems(World::default(), Feature::RolePanel, None).await;
    assert_eq!(found, (vec![], unknown));
    for feature in [Feature::Timeout, Feature::Kick, Feature::Ban] {
        let found = problems(World::default(), feature, None).await;
        assert_eq!(found, (vec![], RANKS.to_vec()));
        let owned = World {
            owner: "104",
            ..World::default()
        };
        let found = problems(owned, feature, None).await;
        assert_eq!(found, (vec![], vec![Check::BotRank]));
    }
}

#[tokio::test]
async fn a_configured_channel_the_person_cannot_see_is_not_named() {
    let world = World::default().denying(ACTOR_ROLE, Permissions::VIEW_CHANNEL);
    let (answer, _) = review(world, Feature::Welcome, None, None).await;
    assert_eq!(answer.as_ref().unwrap().channel, None);
    assert_eq!(lists(answer), (vec![], vec![]));
    // Si no se pudo leer, tampoco se sabe si lo ve. La administración ve todos.
    let world = World::default().replace("/channels/200", 500, json!({}));
    let (answer, _) = review(world.clone(), Feature::Welcome, None, None).await;
    assert_eq!(answer.unwrap().channel, None);
    let admin = World {
        actor: Permissions::ADMINISTRATOR,
        ..world
    };
    let (answer, _) = review(admin, Feature::Welcome, None, None).await;
    assert_eq!(answer.unwrap().channel, Some(OTHER));
}

#[tokio::test]
async fn threads_use_the_permissions_of_their_parent() {
    let threads = WRITE | Permissions::SEND_MESSAGES_IN_THREADS;
    let world = World {
        bot: threads - Permissions::SEND_MESSAGES,
        ..World::default()
    };
    let (answer, queries) = review(world.clone(), Feature::Raffle, Some(206), None).await;
    assert_eq!(answer.as_ref().unwrap().channel, Some(ChannelId::new(206)));
    assert_eq!(lists(answer), (vec![], vec![]));
    assert_eq!(queries, [SERVER, BOT, "/channels/200", ACTOR]);
    let world = World {
        bot: WRITE,
        ..world
    };
    let (answer, _) = review(world, Feature::Raffle, Some(206), None).await;
    assert_eq!(
        answer.unwrap().missing,
        Permissions::SEND_MESSAGES_IN_THREADS
    );
    // En un hilo privado, el bot puede no participar.
    let unread = vec![Check::ChannelVisible, Check::BotPermission];
    let world = World {
        bot: threads,
        ..World::default()
    };
    let (answer, _) = review(world, Feature::Raffle, Some(207), None).await;
    assert_eq!(lists(answer), (vec![], unread));
    // Estas funciones no admiten hilos ni canales de voz.
    for id in [202, 206] {
        let mut place = World::default().channel("202");
        place["type"] = json!(2);
        let world = World::default().replace("/channels/202", 200, place);
        for feature in [Feature::AntiSpam, Feature::Welcome] {
            let (answer, _) = review(world.clone(), feature, Some(id), None).await;
            assert_eq!(lists(answer), (vec![Check::ChannelKind], vec![]), "{id}");
        }
    }
}

#[tokio::test]
async fn an_unread_channel_keeps_the_permissions_sent_with_the_command() {
    // El rol solo gestiona el servidor. El permiso para borrar viene de ese canal.
    let world = World {
        actor: Permissions::MANAGE_GUILD,
        ..World::default()
    };
    let purge = Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES;
    let (_dir, store) = store_with(configured()).await;
    let instance = complete(&store);
    for (status, code) in [(500, 0), (403, 50001)] {
        for (chosen, path) in [(None, "/channels/102"), (Some(OTHER), "/channels/200")] {
            for (granted, allowed) in [(purge, true), (Permissions::VIEW_CHANNEL, false)] {
                let world = world.clone().replace(path, status, failure(code));
                let bench = Bench::new(world).await;
                let mut command = command();
                let resolved = command.data.resolved.channels.get_mut(&OTHER).unwrap();
                resolved.permissions = Some(granted);
                command.member.as_mut().unwrap().permissions = Some(granted);
                let http = &bench.discord.http;
                let purge = Feature::Purge;
                let answer =
                    super::feature(http, &command, GUILD, &instance, purge, chosen, None).await;
                let denied = answer.unwrap().outcome == Outcome::Forbidden;
                assert_eq!(denied, !allowed, "{status} {path}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn an_expired_deadline_is_an_unknown_fact() {
    const SHORT: Duration = Duration::from_millis(700);
    const LONG: Duration = Duration::from_secs(10);
    let limits = Limits {
        facts: SHORT,
        actor: LONG,
    };
    let bench = Bench::new(World {
        slow: Some("/channels/102".into()),
        ..World::default()
    })
    .await;
    let target = Target::plain(HERE);
    let (http, command) = (&bench.discord.http, &command());
    let survey = survey(http, command, GUILD, Some(&target), limits).await;
    assert!(matches!(survey.unwrap().place, Place::Unknown));

    let bench = Bench::new(World {
        slow: Some(ACTOR.into()),
        ..World::default()
    })
    .await;
    let limits = Limits {
        facts: LONG,
        actor: SHORT,
    };
    let survey = super::survey(&bench.discord.http, command, GUILD, None, limits).await;
    assert_eq!(survey.err(), Some(Rejection::Unconfirmed));
}

#[tokio::test]
async fn the_channel_review_reports_effective_permissions() {
    let world = World {
        everyone: Permissions::empty(),
        bot: Permissions::VIEW_CHANNEL | Permissions::EMBED_LINKS | Permissions::ADD_REACTIONS,
        ..World::default()
    };
    let bench = Bench::new(world.clone()).await;
    let found = channel(&bench.discord.http, &command(), GUILD, None).await;
    // Discord ignora los enlaces si no puede escribir.
    let expected = ChannelFinding {
        channel: HERE,
        visible: Fact::Yes,
        granted: Some(Permissions::VIEW_CHANNEL | Permissions::ADD_REACTIONS),
    };
    assert_eq!(found, Ok(expected));
    assert_eq!(bench.queries(), [SERVER, BOT, "/channels/102", ACTOR]);

    for (path, status, visible) in [
        ("/channels/200", 403, Fact::No),
        ("/channels/200", 500, Fact::Unknown),
        (BOT, 500, Fact::Unknown),
    ] {
        let bench = Bench::new(world.clone().replace(path, status, failure(50001))).await;
        let found = channel(&bench.discord.http, &command(), GUILD, Some(OTHER)).await;
        let expected = ChannelFinding {
            channel: OTHER,
            visible,
            granted: None,
        };
        assert_eq!(found, Ok(expected));
    }
}

#[tokio::test]
async fn modules_show_the_first_reason_in_a_fixed_order() {
    use ModuleState::*;
    async fn states(instance: &Instance<'_>) -> Vec<ModuleState> {
        let found = modules(instance).await;
        let order: Vec<_> = found.iter().map(|finding| finding.module).collect();
        assert_eq!(order, Module::ALL);
        found.into_iter().map(|finding| finding.state).collect()
    }
    // Moderación, avisos, roles, encuestas, utilidades, sorteos y recordatorios.
    let (_dir, store) = store_with(configured()).await;
    assert_eq!(states(&complete(&store)).await, [Ready; 7]);
    let blind = Instance {
        sees_members: false,
        ..complete(&store)
    };
    let missing = MissingDependency;
    assert_eq!(
        states(&blind).await,
        [Ready, missing, missing, Ready, Ready, Ready, Ready]
    );

    // El panel de roles funciona sin guardar nada.
    let (_dir, store) = store_with(Settings::default()).await;
    assert_eq!(
        states(&complete(&store)).await,
        [Ready, Unconfigured, Ready, Ready, Ready, Ready, Ready]
    );
    let fixed = Store::fixed(Settings::default());
    assert_eq!(
        states(&complete(&fixed)).await,
        [Ready, missing, Ready, Ready, Ready, Ready, missing]
    );

    let mut paused = Settings::default();
    for module in Module::ALL {
        paused.modules.set(module, false);
    }
    assert_eq!(states(&complete(&Store::fixed(paused))).await, [Paused; 7]);
}

#[tokio::test]
async fn the_current_thread_also_uses_its_parent() {
    let mut command = command();
    command.channel = serde_json::from_value(json!({
        "id": "102", "type": 11, "name": "hilo", "parent_id": "200"
    }))
    .unwrap();
    let bench = Bench::new(World::default()).await;
    let found = channel(&bench.discord.http, &command, GUILD, None).await;
    let found = found.unwrap();
    assert_eq!((found.channel, found.visible), (HERE, Fact::Yes));
    assert_eq!(bench.queries(), [SERVER, BOT, "/channels/200", ACTOR]);
}
