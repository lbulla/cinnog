use crate::output::{OutputDir, OutputPath, Outputs, WriteToDisk, collect_files};
use crate::pipeline::Emit;
use crate::source::SourceIndex;
use crate::watch::{affect_sources, watch_sources};
use bevy_app::{App, AppExit, Plugin, PluginsState};
use bevy_ecs::entity::Entity;
use bevy_ecs::error::{BevyError, ErrorContext, Result};
use bevy_ecs::observer::Observer;
use bevy_ecs::resource::{IsResource, Resource};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::Res;
use bevy_ecs::system::SystemIdMarker;
use bevy_ecs::world::World;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock, mpsc};
use std::time::Instant;
use tiny_http::{Header, Request, Response, Server};

/// Builds the site, serves the [`OutputDir`] at the [`ServeAddr`], and rebuilds whenever files
/// matching a [`FileSource`](crate::FileSource) are added, changed or removed.
///
/// Outputs are served from memory, so removed ones disappear right away. Everything else, like
/// assets, is served from the [`OutputDir`]. Errors are printed instead of ending the process.
pub struct ServePlugin;

impl Plugin for ServePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ServeAddr>()
            .init_resource::<ServedPages>()
            .configure_sets(Emit, WriteToDisk.run_if(|| false))
            .add_systems(Emit, publish_pages)
            .set_error_handler(print_error)
            .set_runner(build_and_serve);
    }
}

type Pages = HashMap<PathBuf, Vec<u8>>;

/// The outputs of the last successful build.
#[derive(Resource, Clone, Default)]
struct ServedPages(Arc<RwLock<Arc<Pages>>>);

impl ServedPages {
    fn current(&self) -> Arc<Pages> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn publish_pages(outputs: Outputs, served: Res<ServedPages>) -> Result {
    let pages = collect_files(&outputs)?
        .into_iter()
        .map(|(file, contents)| (file, contents.0.clone()))
        .collect();
    *served.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(pages);
    Ok(())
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
    let configured = first_build(&mut app);
    if let Some(exit) = app.should_exit() {
        return exit;
    }

    let addr = app.world().resource::<ServeAddr>().0;
    let root = app.world().resource::<OutputDir>().path().to_path_buf();
    let served = app.world().resource::<ServedPages>().clone();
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
            let response = respond(&served.current(), &root, &request);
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
            rebuild(&mut app, &configured);
            println!("rebuilt in {:?}", start.elapsed());
        }
    }
    AppExit::Success
}

/// Returns the entities that exist before building, so later rebuilds can start from there.
fn first_build(app: &mut App) -> HashSet<Entity> {
    app.finish();
    app.cleanup();
    let configured = app
        .world()
        .iter_entities()
        .map(|entity| entity.id())
        .collect();
    app.update();
    configured
}

fn rebuild(app: &mut App, configured: &HashSet<Entity>) {
    reset_to_configured(app.world_mut(), configured);
    app.update();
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

fn respond(pages: &Pages, root: &Path, request: &Request) -> Response<io::Cursor<Vec<u8>>> {
    let site = Site { pages, root };
    match resolve(&site, request.url()) {
        Resolved::File(file) => match site.read(&file) {
            Ok(bytes) => with_content_type(Response::from_data(bytes), &file),
            Err(error) => Response::from_string(error.to_string()).with_status_code(500),
        },
        Resolved::Redirect(location) => Response::from_data(vec![])
            .with_status_code(301)
            .with_header(header("Location", &location)),
        Resolved::NotFound => match site.read(Path::new("404.html")) {
            Ok(page) => with_content_type(Response::from_data(page), Path::new("404.html")),
            Err(_) => Response::from_string("not found"),
        }
        .with_status_code(404),
    }
}

/// The served pages, falling back to files in the output directory.
struct Site<'a> {
    pages: &'a Pages,
    root: &'a Path,
}

impl Site<'_> {
    fn contains(&self, file: &Path) -> bool {
        self.pages.contains_key(file) || self.root.join(file).is_file()
    }

    fn read(&self, file: &Path) -> io::Result<Vec<u8>> {
        match self.pages.get(file) {
            Some(page) => Ok(page.clone()),
            None => std::fs::read(self.root.join(file)),
        }
    }
}

/// Files are relative to the site.
#[derive(Debug, PartialEq)]
enum Resolved {
    File(PathBuf),
    Redirect(String),
    NotFound,
}

fn resolve(site: &Site, url: &str) -> Resolved {
    let path = percent_decode(url.split(['?', '#']).next().unwrap_or("/"));
    let Ok(file) = OutputPath::new(&path).file_path() else {
        return Resolved::NotFound;
    };
    if site.contains(&file) {
        Resolved::File(file)
    } else if !path.ends_with('/') && site.contains(&file.join("index.html")) {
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
    use std::fs;

    #[derive(Component, Clone)]
    struct Note;

    fn note_pages(notes: Query<(Entity, &SourceFile), With<Note>>, mut commands: Commands) {
        for (note, file) in &notes {
            let contents = fs::read_to_string(&file.path).unwrap();
            commands.entity(note).insert((
                OutputPath::new(format!("/{}.txt", file.stem())),
                Contents::from(contents),
            ));
        }
        commands.spawn((OutputPath::new("/index.txt"), Contents::from("index")));
    }

    struct Served {
        content: tempfile::TempDir,
        output: tempfile::TempDir,
        app: App,
        configured: HashSet<Entity>,
    }

    impl Served {
        fn build(notes: &[(&str, &str)]) -> Served {
            let content = tempfile::tempdir().unwrap();
            let output = tempfile::tempdir().unwrap();
            for (name, text) in notes {
                fs::write(content.path().join(name), text).unwrap();
            }
            let mut app = App::new();
            app.add_plugins((
                CinnogPlugin,
                ServePlugin,
                FileSource::new(format!("{}/*.md", content.path().display()), Note),
            ))
            .insert_resource(OutputDir(output.path().to_path_buf()))
            .add_systems(Route, note_pages);
            let configured = first_build(&mut app);
            Served {
                content,
                output,
                app,
                configured,
            }
        }

        fn rebuild(&mut self) {
            rebuild(&mut self.app, &self.configured);
        }

        fn pages(&self) -> Vec<(String, String)> {
            let pages = self.app.world().resource::<ServedPages>().current();
            let mut pages: Vec<_> = pages
                .iter()
                .map(|(file, bytes)| {
                    let text = String::from_utf8(bytes.clone()).unwrap();
                    (file.display().to_string(), text)
                })
                .collect();
            pages.sort();
            pages
        }
    }

    fn pages(pages: &[(&str, &str)]) -> Vec<(String, String)> {
        pages
            .iter()
            .map(|(file, text)| (file.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn pages_follow_their_sources_without_touching_the_output_dir() {
        let mut served = Served::build(&[("a.md", "first"), ("b.md", "doomed")]);
        assert_eq!(
            served.pages(),
            pages(&[
                ("a.txt", "first"),
                ("b.txt", "doomed"),
                ("index.txt", "index")
            ])
        );

        fs::write(served.content.path().join("a.md"), "second").unwrap();
        fs::remove_file(served.content.path().join("b.md")).unwrap();
        served.rebuild();

        assert_eq!(
            served.pages(),
            pages(&[("a.txt", "second"), ("index.txt", "index")])
        );
        assert_eq!(fs::read_dir(served.output.path()).unwrap().count(), 0);
    }

    #[test]
    fn failed_builds_keep_serving_the_previous_pages() {
        let mut served = Served::build(&[("a.md", "first")]);

        fs::write(served.content.path().join("a.md"), "second").unwrap();
        // conflicts with the `/index.txt` every build adds
        fs::write(served.content.path().join("index.md"), "").unwrap();
        served.rebuild();

        assert_eq!(
            served.pages(),
            pages(&[("a.txt", "first"), ("index.txt", "index")])
        );
    }

    struct TestSite {
        pages: Pages,
        disk: tempfile::TempDir,
    }

    impl TestSite {
        fn new(pages: &[&str], disk: &[&str]) -> TestSite {
            let dir = tempfile::tempdir().unwrap();
            for file in disk {
                let file = dir.path().join(file);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "disk").unwrap();
            }
            TestSite {
                pages: pages
                    .iter()
                    .map(|page| (PathBuf::from(page), b"page".to_vec()))
                    .collect(),
                disk: dir,
            }
        }

        fn resolve(&self, url: &str) -> Resolved {
            resolve(&self.site(), url)
        }

        fn read(&self, file: &str) -> String {
            String::from_utf8(self.site().read(Path::new(file)).unwrap()).unwrap()
        }

        fn site(&self) -> Site<'_> {
            Site {
                pages: &self.pages,
                root: self.disk.path(),
            }
        }
    }

    fn file(path: &str) -> Resolved {
        Resolved::File(PathBuf::from(path))
    }

    #[test]
    fn resolves_pages_and_directory_pages() {
        let site = TestSite::new(
            &[
                "index.html",
                "blog/index.html",
                "blog/feed.xml",
                "café/index.html",
            ],
            &[],
        );
        assert_eq!(site.resolve("/"), file("index.html"));
        assert_eq!(site.resolve("/blog/?page=2"), file("blog/index.html"));
        assert_eq!(site.resolve("/blog/feed.xml"), file("blog/feed.xml"));
        assert_eq!(site.resolve("/caf%C3%A9/"), file("café/index.html"));
    }

    #[test]
    fn falls_back_to_the_output_dir() {
        let site = TestSite::new(&["index.html"], &["index.html", "pkg/site.css"]);
        assert_eq!(site.resolve("/pkg/site.css"), file("pkg/site.css"));
        assert_eq!(site.read("pkg/site.css"), "disk");
        assert_eq!(site.read("index.html"), "page");
    }

    #[test]
    fn redirects_directories_without_trailing_slash() {
        let site = TestSite::new(&["blog/index.html"], &["docs/index.html"]);
        assert_eq!(site.resolve("/blog"), Resolved::Redirect("/blog/".into()));
        assert_eq!(site.resolve("/docs"), Resolved::Redirect("/docs/".into()));
    }

    #[test]
    fn does_not_leave_the_root() {
        let site = TestSite::new(&[], &["index.html"]);
        assert_eq!(site.resolve("/../etc/passwd"), Resolved::NotFound);
        assert_eq!(site.resolve("/%2e%2e/etc/passwd"), Resolved::NotFound);
        assert_eq!(site.resolve("/missing/"), Resolved::NotFound);
    }
}
