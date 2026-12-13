//! Compile and run a public C17 consumer against the shared deadline fixture:
//! the generated purchase, staged as steps, ends its commit with a typed
//! timeout under a 1000 ms handle and waits past 60 s with no deadline.
use super::*;

#[test]
#[ignore = "requires TB_DEADLINE_FIXTURE_DIR, real TypeDB and the C shared library"]
fn c_staged_deadline_none_and_typed_timeout_direct_and_proxy() {
    let dir = PathBuf::from(std::env::var("TB_DEADLINE_FIXTURE_DIR").expect("fixture directory"));
    let live: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("fixture.json")).unwrap()).unwrap();
    let library = native_library().expect("C shared library");
    let library_dir = library.parent().unwrap();
    let http_port = std::env::var("TYPEDB_HTTP_PORT").expect("TYPEDB_HTTP_PORT");
    let consumer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/deadline_live.c");
    for transport in ["direct", "proxy"] {
        let entry = &live["entries"][format!("c-{transport}")];
        // The fixture's databases are keyless; the package declares the
        // purchase's keys so the generated layer can look its players up.
        let fixture = purchase_package::package_in_scope(
            &purchase_package::keyed_source(),
            "fixture",
            entry["scope"].as_str().unwrap(),
            live["profile"].as_str().unwrap(),
        );
        let stage = TempDirectory::new("deadline-live");
        write_package(&fixture.package, stage.path());
        let binary = stage.path().join("consumer");
        let compile = Command::new("gcc")
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
            ])
            .arg("-I")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(stage.path().join("src/models.c"))
            .arg(&consumer)
            .arg("-L")
            .arg(library_dir)
            .arg("-ltype_bridge_c")
            .arg(format!("-Wl,-rpath,{}", library_dir.display()))
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "C compile: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let run = Command::new(binary)
            .arg(transport)
            .arg(entry["address"].as_str().unwrap())
            .arg(&http_port)
            .arg(entry["database"].as_str().unwrap())
            .arg(entry["endpoint"].as_str().unwrap_or("unused"))
            .arg(entry["arm"].as_str().unwrap())
            .output()
            .unwrap();
        eprint!("{}", String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success(), "C {transport} failed");
    }
}
