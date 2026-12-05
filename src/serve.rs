use crate::output::{OutputDir, OutputPath};
use crate::source::SourceIndex;
use crate::watch::{affect_sources, watch_sources};
use bevy_app::{App, AppExit, Plugin, PluginsState};
use bevy_ecs::entity::Entity;
use bevy_ecs::error::{BevyError, ErrorContext};
use bevy_ecs::observer::Observer;
use bevy_ecs::resource::{IsResource, Resource};
use bevy_ecs::system::SystemIdMarker;
use bevy_ecs::world::World;
use std::collections::HashSet;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;
use tiny_http::{Header, Request, Response, Server};

/// Builds the site, serves the [`OutputDir`] at the [`ServeAddr`], and rebuilds whenever files
/// matching a [`FileSource`](crate::FileSource) are added, changed or removed.
pub struct ServePlugin;

impl Plugin for ServePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ServeAddr>()
            .set_error_handler(print_error)
            .set_runner(build_and_serve);
    }
}

fn print_error(error: BevyError, context: ErrorContext) {
    eprintln!("{context}:\n{error}");
}

/// Defaults to `127.0.0.1:3000`.
#[derive(Resource, Clone, Copy, Debug)]
pub struct ServeAddr(pub SocketAddr);

impl Default for ServeAddr {
    fn default() -> Self {
        ServeAddr(([127, 0, 0, 1], 3000).into())
    }
}

fn build_and_serve(mut app: App) -> AppExit {
    while app.plugins_state() == PluginsState::Adding {
        std::thread::yield_now();
    }
    app.finish();
    app.cleanup();
    let configured: HashSet<Entity> = app
        .world()
        .iter_entities()
        .map(|entity| entity.id())
        .collect();
    app.update();
    if let Some(exit) = app.should_exit() {
        return exit;
    }

    let addr = app.world().resource::<ServeAddr>().0;
    let root = app.world().resource::<OutputDir>().path().to_path_buf();
    let server = match Server::http(addr) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("failed to serve at {addr}: {error}");
            return AppExit::error();
        }
    };
    println!("serving {} at http://{addr}", root.display());
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let response = respond(&root, &request);
            let _ = request.respond(response);
        }
    });

    let (sender, changes) = mpsc::channel();
    let _watcher = match watch_sources(app.world(), sender) {
        Ok(watcher) => watcher,
        Err(error) => {
            eprintln!("failed to watch the sources, changes won't rebuild the site: {error}");
            loop {
                std::thread::park();
            }
        }
    };
    for batch in changes {
        let relevant = match batch {
            Ok(events) => affect_sources(app.world(), &events),
            Err(errors) => {
                eprintln!("watching the sources failed: {errors:?}");
                false
            }
        };
        if relevant {
            let start = Instant::now();
            reset_to_configured(app.world_mut(), &configured);
            app.update();
            println!("rebuilt in {:?}", start.elapsed());
        }
    }
    AppExit::Success
}

/// Despawns the data entities the last build created. Resources, systems and observers stay.
fn reset_to_configured(world: &mut World, configured: &HashSet<Entity>) {
    let built: Vec<Entity> = world
        .iter_entities()
        .filter(|entity| !configured.contains(&entity.id()))
        .filter(|entity| {
            !(entity.contains::<IsResource>()
                || entity.contains::<SystemIdMarker>()
                || entity.contains::<Observer>())
        })
        .map(|entity| entity.id())
        .collect();
    for entity in built {
        let _ = world.try_despawn(entity);
    }
    if let Some(mut index) = world.get_resource_mut::<SourceIndex>() {
        index.0.clear();
    }
}

fn respond(root: &Path, request: &Request) -> Response<io::Cursor<Vec<u8>>> {
    match resolve(root, request.url()) {
        Resolved::File(file) => match std::fs::read(&file) {
            Ok(bytes) => with_content_type(Response::from_data(bytes), &file),
            Err(error) => Response::from_string(error.to_string()).with_status_code(500),
        },
        Resolved::Redirect(location) => Response::from_data(vec![])
            .with_status_code(301)
            .with_header(header("Location", &location)),
        Resolved::NotFound => match std::fs::read(root.join("404.html")) {
            Ok(page) => with_content_type(Response::from_data(page), Path::new("404.html")),
            Err(_) => Response::from_string("not found"),
        }
        .with_status_code(404),
    }
}

#[derive(Debug, PartialEq)]
enum Resolved {
    File(PathBuf),
    Redirect(String),
    NotFound,
}

fn resolve(root: &Path, url: &str) -> Resolved {
    let path = percent_decode(url.split(['?', '#']).next().unwrap_or("/"));
    let Ok(file) = OutputPath::new(&path).file_path() else {
        return Resolved::NotFound;
    };
    let file = root.join(file);
    if file.is_file() {
        Resolved::File(file)
    } else if !path.ends_with('/') && file.join("index.html").is_file() {
        Resolved::Redirect(format!("{path}/"))
    } else {
        Resolved::NotFound
    }
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                i += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn with_content_type<R: io::Read>(response: Response<R>, file: &Path) -> Response<R> {
    let mime = mime_guess::from_path(file).first_or_octet_stream();
    response
        .with_header(header("Content-Type", mime.as_ref()))
        .with_header(header("Cache-Control", "no-cache"))
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("header names and values are ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use bevy_ecs::prelude::*;

    #[derive(Component, Clone)]
    struct Note;

    fn note_pages(notes: Query<(Entity, &SourceFile), With<Note>>, mut commands: Commands) {
        for (note, file) in &notes {
            let contents = std::fs::read_to_string(&file.path).unwrap();
            commands.entity(note).insert((
                OutputPath::new(format!("/{}.txt", file.stem())),
                Contents::from(contents),
            ));
        }
        commands.spawn((OutputPath::new("/index.txt"), Contents::from("index")));
    }

    #[test]
    fn rebuilding_after_a_reset_reflects_changed_sources() {
        let content = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        std::fs::write(content.path().join("a.md"), "first").unwrap();
        let mut app = App::new();
        app.add_plugins((
            CinnogPlugin,
            FileSource::new(format!("{}/*.md", content.path().display()), Note),
        ))
        .insert_resource(OutputDir(output.path().to_path_buf()))
        .add_systems(Route, note_pages);
        app.finish();
        app.cleanup();
        let configured: HashSet<Entity> = app
            .world()
            .iter_entities()
            .map(|entity| entity.id())
            .collect();
        app.update();

        std::fs::write(content.path().join("a.md"), "second").unwrap();
        std::fs::write(content.path().join("b.md"), "new").unwrap();
        reset_to_configured(app.world_mut(), &configured);
        app.update();

        let read = |file: &str| std::fs::read_to_string(output.path().join(file)).unwrap();
        assert_eq!(read("a.txt"), "second");
        assert_eq!(read("b.txt"), "new");
        assert_eq!(read("index.txt"), "index");
        let mut notes = app.world_mut().query_filtered::<(), With<Note>>();
        assert_eq!(notes.iter(app.world()).count(), 2);
    }

    fn site() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "index.html",
            "blog/index.html",
            "blog/feed.xml",
            "café/index.html",
        ] {
            let file = dir.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        dir
    }

    #[test]
    fn resolves_files_and_directory_pages() {
        let site = site();
        let root = site.path();
        assert_eq!(resolve(root, "/"), Resolved::File(root.join("index.html")));
        assert_eq!(
            resolve(root, "/blog/?page=2"),
            Resolved::File(root.join("blog/index.html"))
        );
        assert_eq!(
            resolve(root, "/blog/feed.xml"),
            Resolved::File(root.join("blog/feed.xml"))
        );
        assert_eq!(
            resolve(root, "/caf%C3%A9/"),
            Resolved::File(root.join("café/index.html"))
        );
    }

    #[test]
    fn redirects_directories_without_trailing_slash() {
        let site = site();
        assert_eq!(
            resolve(site.path(), "/blog"),
            Resolved::Redirect("/blog/".into())
        );
    }

    #[test]
    fn does_not_leave_the_root() {
        let site = site();
        assert_eq!(resolve(site.path(), "/../etc/passwd"), Resolved::NotFound);
        assert_eq!(
            resolve(site.path(), "/%2e%2e/etc/passwd"),
            Resolved::NotFound
        );
        assert_eq!(resolve(site.path(), "/missing/"), Resolved::NotFound);
    }
}
