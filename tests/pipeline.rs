use bevy_app::{App, Update};
use bevy_ecs::prelude::*;
use cinnog::prelude::*;
use std::fs;
use std::sync::{Arc, Mutex};

fn app_writing_to(dir: &tempfile::TempDir) -> App {
    let mut app = App::new();
    app.add_plugins(CinnogPlugin)
        .insert_resource(OutputDir(dir.path().to_path_buf()));
    app
}

#[derive(Component)]
struct Title(String);

#[derive(Component)]
struct Page;

#[test]
fn outputs_are_written_to_the_output_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_writing_to(&dir);
    app.add_systems(Source, |mut commands: Commands| {
        commands.spawn(Title("Hello".into()));
        commands.spawn(Title("World".into()));
    })
    .add_systems(
        Route,
        |titles: Query<(Entity, &Title)>, mut commands: Commands| {
            for (entity, title) in &titles {
                let slug = title.0.to_lowercase();
                commands
                    .entity(entity)
                    .insert((OutputPath::new(format!("/{slug}/")), Page));
            }
            commands.spawn((
                OutputPath::new("/robots.txt"),
                Contents::from("User-agent: *"),
            ));
        },
    )
    .add_systems(
        Render,
        |pages: Query<(Entity, &Title), With<Page>>, mut commands: Commands| {
            for (entity, title) in &pages {
                commands
                    .entity(entity)
                    .insert(Contents::from(format!("<h1>{}</h1>", title.0)));
            }
        },
    );

    app.run();

    let read = |path: &str| fs::read_to_string(dir.path().join(path)).unwrap();
    assert_eq!(read("hello/index.html"), "<h1>Hello</h1>");
    assert_eq!(read("world/index.html"), "<h1>World</h1>");
    assert_eq!(read("robots.txt"), "User-agent: *");
}

#[test]
fn phases_run_in_order_after_update() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_writing_to(&dir);
    let log = Arc::new(Mutex::new(vec![]));
    let record = |name: &'static str| {
        let log = log.clone();
        move || log.lock().unwrap().push(name)
    };
    // added in reverse to make sure the order does not come from registration order
    app.add_systems(Emit, record("emit"))
        .add_systems(Render, record("render"))
        .add_systems(Route, record("route"))
        .add_systems(Transform, record("transform"))
        .add_systems(Source, record("source"))
        .add_systems(Update, record("update"));

    app.run();

    assert_eq!(
        *log.lock().unwrap(),
        ["update", "source", "transform", "route", "render", "emit"]
    );
}

#[derive(Component)]
struct Markdown(String);

#[derive(Component)]
struct Html(String);

fn markdown_to_html(markdown: Query<(Entity, &Markdown)>, mut commands: Commands) {
    for (entity, markdown) in &markdown {
        commands
            .entity(entity)
            .insert(Html(format!("<p>{}</p>", markdown.0)));
    }
}

fn shout(mut html: Query<&mut Html>) {
    for mut html in &mut html {
        html.0 = html.0.to_uppercase();
    }
}

#[test]
fn produces_orders_systems_and_applies_commands() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_writing_to(&dir);
    app.add_systems(Source, |mut commands: Commands| {
        commands.spawn(Markdown("hi".into()));
    })
    .add_systems(
        Transform,
        (
            // registered first, but must run after `Html` was inserted
            shout.after(Produces::<Html>::default()),
            markdown_to_html.in_set(Produces::<Html>::default()),
        ),
    );

    app.update();

    let mut html = app.world_mut().query::<&Html>();
    let html: Vec<_> = html.iter(app.world()).map(|html| html.0.clone()).collect();
    assert_eq!(html, ["<P>HI</P>"]);
}

#[test]
#[should_panic(expected = "no renderer handled it")]
fn outputs_without_contents_fail_the_build() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_writing_to(&dir);
    app.add_systems(Route, |mut commands: Commands| {
        commands.spawn(OutputPath::new("/forgotten/"));
    });

    app.run();
}

#[test]
#[should_panic(expected = "are both written to")]
fn conflicting_outputs_fail_the_build() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_writing_to(&dir);
    app.add_systems(Route, |mut commands: Commands| {
        commands.spawn((OutputPath::new("/about/"), Contents::from("a")));
        commands.spawn((OutputPath::new("/about/index.html"), Contents::from("b")));
    });

    app.run();
}
