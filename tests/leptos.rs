use bevy_app::App;
use bevy_ecs::prelude::*;
use cinnog::prelude::*;
use cinnog::{expect_resource, run_system_with_input, use_page};
use leptos::prelude::*;
use leptos_meta::{MetaTags, Title, provide_meta_context};
use std::sync::{Mutex, Once};

fn leptos_env() {
    static ENV: Once = Once::new();
    // SAFETY: runs once, before any test reads the environment
    ENV.call_once(|| unsafe { std::env::set_var("LEPTOS_OUTPUT_NAME", "test") });
}

#[derive(Resource, Clone)]
struct SiteName(String);

#[derive(Component)]
struct Greeting(String);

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

#[component]
fn GreetingPage() -> impl IntoView {
    let site = expect_resource::<SiteName>().0;
    let greeting = run_system_with_input(
        |In(page): In<Entity>, greetings: Query<&Greeting>| greetings.get(page).unwrap().0.clone(),
        use_page(),
    );
    view! {
        <Title text=site />
        <h1>{greeting}</h1>
    }
}

fn route(mut commands: Commands) {
    for (path, greeting) in [("/hello/", "Hello"), ("/bye/", "Bye")] {
        commands.spawn((
            OutputPath::new(path),
            Greeting(greeting.into()),
            LeptosPage::new(GreetingPage),
        ));
    }
}

#[test]
fn pages_render_with_their_entity_resources_and_meta_tags() {
    let dir = tempfile::tempdir().unwrap();
    leptos_env();
    let mut app = App::new();
    app.add_plugins((CinnogPlugin, LeptosPlugin::new(shell)))
        .insert_resource(OutputDir(dir.path().to_path_buf()))
        .insert_resource(SiteName("Cinnog".into()))
        .add_systems(Route, route);

    app.update();

    let hello = std::fs::read_to_string(dir.path().join("hello/index.html")).unwrap();
    assert!(hello.contains("<title>Cinnog</title>"), "{hello}");
    assert!(hello.contains("<h1>Hello</h1>"), "{hello}");
    let bye = std::fs::read_to_string(dir.path().join("bye/index.html")).unwrap();
    assert!(bye.contains("<h1>Bye</h1>"), "{bye}");

    assert_eq!(app.world().resource::<SiteName>().0, "Cinnog");
    let mut greetings = app.world_mut().query::<&Greeting>();
    assert_eq!(greetings.iter(app.world()).count(), 2);
}

#[component]
fn BrokenPage() -> impl IntoView {
    if true {
        panic!("boom");
    }
}

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn a_panicking_page_is_reported_without_breaking_other_pages() {
    let dir = tempfile::tempdir().unwrap();
    leptos_env();
    let mut app = App::new();
    app.set_error_handler(|error, _| ERRORS.lock().unwrap().push(error.to_string()))
        .add_plugins((CinnogPlugin, LeptosPlugin::new(shell)))
        .insert_resource(OutputDir(dir.path().to_path_buf()))
        .insert_resource(SiteName("Cinnog".into()))
        .add_systems(Route, route)
        .add_systems(Route, |mut commands: Commands| {
            commands.spawn((OutputPath::new("/broken/"), LeptosPage::new(BrokenPage)));
        });

    app.update();

    let errors = ERRORS.lock().unwrap();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("rendering `/broken/` panicked: boom")),
        "{errors:?}"
    );
    let mut rendered = app
        .world_mut()
        .query_filtered::<&Contents, bevy_ecs::query::With<Greeting>>();
    assert_eq!(rendered.iter(app.world()).count(), 2);
}
