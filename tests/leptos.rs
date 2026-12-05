use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_ecs::query::With;
use bevy_ecs::system::ScheduleSystem;
use cinnog::prelude::*;
use cinnog::{expect_page_component, expect_resource, use_page_component};
use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use std::sync::{Mutex, Once};
use tempfile::TempDir;

fn leptos_env() {
    static ENV: Once = Once::new();
    // SAFETY: runs once, before any test reads the environment
    ENV.call_once(|| unsafe { std::env::set_var("LEPTOS_OUTPUT_NAME", "test") });
}

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn errors_mentioning(text: &str) -> Vec<String> {
    let errors = ERRORS.lock().unwrap();
    errors
        .iter()
        .filter(|error| error.contains(text))
        .cloned()
        .collect()
}

#[derive(Resource, Clone)]
struct SiteName(String);

#[derive(Component, Clone)]
struct Greeting(String);

#[derive(Component, Clone)]
struct Farewell(String);

fn shell(_options: LeptosOptions, page: AnyView) -> impl IntoView {
    provide_meta_context();
    view! {
        <html>
            <head>
                <MetaTags />
            </head>
            <body>
                <Title text="Default" />
                {page}
            </body>
        </html>
    }
}

fn build<M>(routes: impl IntoScheduleConfigs<ScheduleSystem, M>) -> (App, TempDir) {
    leptos_env();
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.set_error_handler(|error, _| ERRORS.lock().unwrap().push(error.to_string()))
        .add_plugins((CinnogPlugin, LeptosPlugin::new(shell)))
        .insert_resource(OutputDir(dir.path().to_path_buf()))
        .insert_resource(SiteName("Cinnog".into()))
        .add_systems(Route, routes);
    app.update();
    (app, dir)
}

fn read(dir: &TempDir, file: &str) -> String {
    std::fs::read_to_string(dir.path().join(file)).unwrap()
}

#[component]
fn GreetingPage(greeting: Greeting) -> impl IntoView {
    let site = expect_resource::<SiteName>().0;
    view! {
        <Title text=site />
        <h1>{greeting.0}</h1>
    }
}

fn route_greetings(mut commands: Commands) {
    for (path, greeting) in [("/hello/", "Hello"), ("/bye/", "Bye")] {
        commands.spawn((
            OutputPath::new(path),
            Greeting(greeting.into()),
            LeptosPage::new(|greeting: Greeting| view! { <GreetingPage greeting /> }),
        ));
    }
}

#[test]
fn pages_get_components_of_their_entity_as_props() {
    let (_app, dir) = build(route_greetings);

    let hello = read(&dir, "hello/index.html");
    assert!(hello.contains("<title>Cinnog</title>"), "{hello}");
    assert!(hello.contains("<h1>Hello</h1>"), "{hello}");
    assert!(read(&dir, "bye/index.html").contains("<h1>Bye</h1>"));
}

#[test]
fn pages_missing_their_data_name_the_component() {
    let (mut app, _dir) = build(|mut commands: Commands| {
        commands.spawn((
            OutputPath::new("/no-greeting/"),
            LeptosPage::new(|greeting: Greeting, farewell: Farewell| {
                view! { <p>{greeting.0} {farewell.0}</p> }
            }),
        ));
    });

    let errors = errors_mentioning("/no-greeting/");
    assert!(
        errors
            .iter()
            .any(|error| error.contains("`/no-greeting/` needs `") && error.contains("Greeting`")),
        "{errors:?}"
    );
    let mut rendered = app.world_mut().query::<&Contents>();
    assert_eq!(rendered.iter(app.world()).count(), 0);
}

#[component]
fn ComponentsPage() -> impl IntoView {
    let greeting = expect_page_component::<Greeting>().0;
    let farewell = use_page_component::<Farewell>().map(|farewell| farewell.0);
    view! { <p>{greeting} ", " {farewell.unwrap_or_else(|| "no farewell".into())}</p> }
}

#[test]
fn components_read_the_page_entity() {
    let (_app, dir) = build(|mut commands: Commands| {
        commands.spawn((
            OutputPath::new("/components/"),
            Greeting("Hi".into()),
            LeptosPage::new(ComponentsPage),
        ));
    });

    let page = read(&dir, "components/index.html");
    assert!(page.contains("Hi"), "{page}");
    assert!(page.contains("no farewell"), "{page}");
}

#[component]
fn BrokenPage() -> impl IntoView {
    if true {
        panic!("boom");
    }
}

#[test]
fn a_panicking_page_is_reported_without_breaking_other_pages() {
    let (mut app, _dir) = build((route_greetings, |mut commands: Commands| {
        commands.spawn((OutputPath::new("/broken/"), LeptosPage::new(BrokenPage)));
    }));

    let errors = errors_mentioning("rendering `/broken/` panicked: boom");
    assert_eq!(errors.len(), 1, "{:?}", ERRORS.lock().unwrap());
    let mut rendered = app
        .world_mut()
        .query_filtered::<&Contents, With<Greeting>>();
    assert_eq!(rendered.iter(app.world()).count(), 2);
}
