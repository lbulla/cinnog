use bevy_app::App;
use bevy_ecs::prelude::*;
use cinnog::prelude::*;
use std::fs;
use std::sync::Mutex;
use tempfile::TempDir;

fn site(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, contents) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    dir
}

static ERRORS: Mutex<Vec<String>> = Mutex::new(vec![]);

fn errors_mentioning(needle: &str) -> Vec<String> {
    ERRORS
        .lock()
        .unwrap()
        .iter()
        .filter(|error| error.contains(needle))
        .cloned()
        .collect()
}

fn app(plugins: Vec<StaticFiles>) -> (App, TempDir) {
    let output = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.set_error_handler(|error, _| ERRORS.lock().unwrap().push(error.to_string()))
        .add_plugins(CinnogPlugin)
        .insert_resource(OutputDir(output.path().to_path_buf()));
    for plugin in plugins {
        app.add_plugins(plugin);
    }
    (app, output)
}

fn build(plugins: Vec<StaticFiles>) -> TempDir {
    let (mut app, output) = app(plugins);
    app.update();
    output
}

fn is_empty(dir: &TempDir) -> bool {
    fs::read_dir(dir.path()).unwrap().next().is_none()
}

fn pattern(dir: &TempDir, pattern: &str) -> String {
    format!("{}/{pattern}", dir.path().display())
}

#[test]
fn files_keep_their_path_below_the_base() {
    let source = site(&[
        ("static/favicon.ico", "icon"),
        ("static/css/site.css", "body {}"),
    ]);
    let output = build(vec![StaticFiles::new(pattern(&source, "static/**/*"))]);

    let read = |path: &str| fs::read_to_string(output.path().join(path)).unwrap();
    assert_eq!(read("favicon.ico"), "icon");
    assert_eq!(read("css/site.css"), "body {}");
}

#[test]
fn files_can_be_placed_below_a_path() {
    let source = site(&[("vendor/lib/x.js", "x")]);
    let output = build(vec![
        StaticFiles::new(pattern(&source, "vendor/**/*.js")).at("assets"),
    ]);

    assert_eq!(
        fs::read_to_string(output.path().join("assets/lib/x.js")).unwrap(),
        "x"
    );
}

#[test]
fn plain_paths_place_their_file_at_the_root() {
    let source = site(&[("extra/CNAME", "cinnog.dev")]);
    let output = build(vec![StaticFiles::new(pattern(&source, "extra/CNAME"))]);

    assert_eq!(
        fs::read_to_string(output.path().join("CNAME")).unwrap(),
        "cinnog.dev"
    );
}

#[test]
fn files_of_several_static_sources_are_reported() {
    let source = site(&[("static/a.txt", "a")]);
    let output = build(vec![
        StaticFiles::new(pattern(&source, "static/*")),
        StaticFiles::new(pattern(&source, "static/*.txt")).at("/text/"),
    ]);

    let file = source.path().join("static/a.txt");
    let errors = errors_mentioning(&file.display().to_string());
    assert!(
        errors
            .iter()
            .any(|error| error.contains("is matched by several StaticFiles")),
        "{errors:?}"
    );
    assert!(is_empty(&output));
}

#[test]
fn static_files_collide_with_other_outputs() {
    let source = site(&[("static/colliding.txt", "static")]);
    let (mut app, output) = app(vec![StaticFiles::new(pattern(&source, "static/*"))]);
    app.add_systems(Route, |mut commands: Commands| {
        commands.spawn((OutputPath::new("/colliding.txt"), Contents::from("route")));
    });
    app.update();

    assert!(!errors_mentioning("colliding.txt").is_empty());
    assert!(is_empty(&output));
}
