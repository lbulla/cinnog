use bevy_app::App;
use bevy_ecs::prelude::*;
use cinnog::prelude::*;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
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

fn pattern(dir: &TempDir, pattern: &str) -> String {
    format!("{}/{pattern}", dir.path().display())
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(CinnogPlugin);
    app
}

fn relative_paths<F: bevy_ecs::query::QueryFilter>(app: &mut App) -> Vec<PathBuf> {
    let mut files = app.world_mut().query_filtered::<&SourceFile, F>();
    let mut paths: Vec<_> = files
        .iter(app.world())
        .map(|file| file.relative().to_path_buf())
        .collect();
    paths.sort();
    paths
}

#[derive(Component, Clone)]
struct Post;

#[derive(Component, Clone)]
struct Content;

#[test]
fn globs_spawn_one_tagged_entity_per_file() {
    let dir = site(&[
        ("blog/hello.md", ""),
        ("blog/2024/nested.md", ""),
        ("blog/notes.txt", ""),
    ]);
    let mut app = app();
    app.add_plugins(FileSource::new(pattern(&dir, "blog/**/*.md"), Post));

    app.update();

    assert_eq!(
        relative_paths::<With<Post>>(&mut app),
        [Path::new("2024/nested.md"), Path::new("hello.md")]
    );
}

#[test]
fn single_star_does_not_cross_directories() {
    let dir = site(&[("blog/hello.md", ""), ("blog/2024/nested.md", "")]);
    let mut app = app();
    app.add_plugins(FileSource::new(pattern(&dir, "blog/*.md"), Post));

    app.update();

    assert_eq!(
        relative_paths::<With<Post>>(&mut app),
        [Path::new("hello.md")]
    );
}

#[test]
fn plain_paths_match_a_single_file() {
    let dir = site(&[("about.md", ""), ("other.md", "")]);
    let mut app = app();
    app.add_plugins(FileSource::new(pattern(&dir, "about.md"), Content));

    app.update();

    assert_eq!(
        relative_paths::<With<Content>>(&mut app),
        [Path::new("about.md")]
    );
}

#[test]
fn overlapping_sources_share_an_entity() {
    let dir = site(&[("blog/hello.md", ""), ("about.md", "")]);
    let mut app = app();
    app.add_plugins((
        FileSource::new(pattern(&dir, "**/*.md"), Content),
        FileSource::new(pattern(&dir, "blog/*.md"), Post),
    ));

    app.update();

    let mut files = app.world_mut().query::<(&SourceFile, Has<Post>)>();
    let mut files: Vec<_> = files.iter(app.world()).collect();
    files.sort_by_key(|(file, _)| file.path.clone());
    assert_eq!(files.len(), 2);
    let (about, about_is_post) = files[0];
    let (hello, hello_is_post) = files[1];
    assert!(!about_is_post);
    assert!(hello_is_post);
    assert_eq!(hello.matches.len(), 2);
    assert_eq!(hello.relative(), Path::new("hello.md"));
    assert_eq!(about.relative(), Path::new("about.md"));
    assert_eq!(relative_paths::<With<Content>>(&mut app).len(), 2);
}

#[test]
#[should_panic(expected = "is not a file")]
fn missing_files_fail_the_build() {
    let dir = site(&[]);
    let mut app = app();
    app.add_plugins(FileSource::new(pattern(&dir, "missing.md"), Content));

    app.update();
}

#[derive(Component, Deserialize, Debug, PartialEq)]
struct PostMeta {
    title: String,
    #[serde(default)]
    draft: bool,
}

#[derive(Component, Clone)]
struct Person;

#[derive(Component, Deserialize, Debug, PartialEq)]
struct Profile {
    name: String,
    age: u8,
}

#[test]
fn formats_produce_data_that_is_extracted_per_tag() {
    let dir = site(&[
        ("blog/hello.md", "---\ntitle: Hello\n---\n# Hi\n"),
        ("people/paul.ron", "(name: \"Paul\", age: 66)"),
    ]);
    let mut app = app();
    app.add_plugins((
        FileSource::new(pattern(&dir, "blog/*.md"), Post),
        FileSource::new(pattern(&dir, "people/*.ron"), Person),
        MarkdownPlugin,
        RonPlugin,
        Extract::<PostMeta, With<Post>>::default(),
        Extract::<Profile, With<Person>>::default(),
    ));

    app.update();

    let mut posts = app.world_mut().query::<(&PostMeta, &Html)>();
    let (meta, html) = posts.single(app.world()).unwrap();
    assert_eq!(
        meta,
        &PostMeta {
            title: "Hello".into(),
            draft: false
        }
    );
    assert_eq!(html.0, "<h1>Hi</h1>\n");

    let mut people = app.world_mut().query::<&Profile>();
    let profile = people.single(app.world()).unwrap();
    assert_eq!(
        profile,
        &Profile {
            name: "Paul".into(),
            age: 66
        }
    );
}

#[test]
#[should_panic(expected = "people/broken.ron: missing field `age`")]
fn extraction_errors_name_the_file() {
    let dir = site(&[("people/broken.ron", "(name: \"Paul\")")]);
    let mut app = app();
    app.add_plugins((
        FileSource::new(pattern(&dir, "people/*.ron"), Person),
        RonPlugin,
        Extract::<Profile, With<Person>>::default(),
    ));

    app.update();
}
