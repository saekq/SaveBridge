//! Game profiles from the profiles folder, naming games, and saves found
//! inside Proton and Wine prefixes. This file runs as its own process
//! because it points `SAVEBRIDGE_HOME` at a sandbox; everything is in one
//! test so nothing else in the process sees the variable change.

use savebridge_core::convert::{self, Request};
use savebridge_core::formats::{self, Target, WriteOptions};
use savebridge_core::json::Value;
use savebridge_core::{locations, prefixes, profiles, Blob, Platform, SaveSet, Slot};

fn ps5_set() -> SaveSet {
    let mut set = SaveSet::new("loose", Platform::Ps5);
    set.title.ps_title_id = Some("PPSA77821".into());
    let mut s = Slot::new("SAVEDATA00");
    s.display_name = "Saltmarsh Lighthouse, 41%".into();
    s.blobs.push(Blob::from_bytes("progress.sav", b"DWOS\x02\x00\x00\x00chapter three".to_vec()));
    set.slots.push(s);
    set
}

fn opts() -> WriteOptions {
    WriteOptions { overwrite: true, dry_run: false, keys: Default::default() }
}

#[test]
fn profiles_naming_and_prefixes() {
    let home = savebridge_core::util::test_dir("profiles-home");
    std::env::set_var("SAVEBRIDGE_HOME", &home);

    // Without a profiles folder, only the built-in profiles.
    let (all, problems) = profiles::load();
    assert!(!all.is_empty() && all.iter().all(|p| p.source == "built-in"));
    assert!(problems.is_empty());

    // A broken file and an oversized one are skipped with a reason; a good
    // one is used, its id taken from the file name.
    let dir = profiles::user_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("broken.json"), "{not json").unwrap();
    std::fs::write(dir.join("huge.json"), vec![b' '; 70_000]).unwrap();
    std::fs::write(dir.join("notes.txt"), "not a profile").unwrap();
    std::fs::write(
        dir.join("drift.json"),
        r#"{"name":"Driftwood Odyssey","ps":{"title_ids":["PPSA77821"]},
            "cross_platform":{"status":"confirmed","note":"Checked on a PS5 and the Game Pass PC build."},
            "fields":[{"file":"progress.sav","at":0,"size":4,"type":"str","name":"magic"}]}"#,
    )
    .unwrap();
    let (all, problems) = profiles::load();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems.iter().any(|p| p.reason.contains("JSON")));
    assert!(problems.iter().any(|p| p.reason.contains("64 KB")));
    let drift = all.iter().find(|p| p.id == "drift").expect("id from the file name");
    assert_eq!((drift.source, drift.fields.len()), ("yours", 1));

    // It knows the PS5 copy by its title id.
    let set = ps5_set();
    assert_eq!(profiles::match_set(&set).unwrap().name, "Driftwood Odyssey");

    // Naming the Xbox copy with the same name joins the ids in that file.
    let p = profiles::name_game(&profiles::Naming {
        name: "driftwood odyssey".into(),
        xbox_title_id: Some("4d7f0d1e".into()),
        package: Some("SampleStudio.DriftwoodOdyssey_c8w4m2k6r9t1y!App".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(p.id, "drift");
    assert_eq!(p.xbox_title_id.as_deref(), Some("4D7F0D1E"));
    assert_eq!(p.ps_title_ids, vec!["PPSA77821".to_string()]);
    assert_eq!(p.package.as_deref(), Some("SampleStudio.DriftwoodOdyssey_c8w4m2k6r9t1y"));
    assert!(p.raw.get("fields").is_some(), "what the file had is kept");

    // A new name starts a new file; nonsense is refused.
    let q = profiles::name_game(&profiles::Naming { name: "Lantern Coast".into(), ps_title_id: Some("PPSA77822".into()), ..Default::default() }).unwrap();
    assert_eq!(q.id, "lantern-coast");
    assert!(dir.join("lantern-coast.json").is_file());
    assert!(profiles::name_game(&profiles::Naming { name: " ".into(), ps_title_id: Some("PPSA77822".into()), ..Default::default() }).is_err());
    assert!(profiles::name_game(&profiles::Naming { name: "No ids".into(), ..Default::default() }).is_err());
    assert!(profiles::name_game(&profiles::Naming { name: "Bad\u{7}name".into(), ps_title_id: Some("PPSA77822".into()), ..Default::default() }).is_err());

    // A profile that marks cross-platform saves as confirmed turns the
    // conversion's warning into information.
    let work = savebridge_core::util::test_dir("profiles-work");
    formats::by_id("ps5-folder").unwrap().write(&set, &Target::new("ps5-folder", work.join("export")).with_opt("title_id", "PPSA77821"), &opts()).unwrap();
    let preview = convert::preview(&Request::new(work.join("export").join("PPSA77821"), Target::new("scarlett", work.join("ScarlettPort/data/4D7F0D1E/saves")))).unwrap();
    let cross: Vec<&Value> = preview.get("notes").and_then(Value::as_arr).unwrap().iter().filter(|n| n.get("code").and_then(Value::as_str) == Some("CROSS_PLATFORM_UNVERIFIED")).collect();
    assert_eq!(cross.len(), 1, "{preview:?}");
    assert_eq!(cross[0].get("severity").and_then(Value::as_str), Some("info"));
    assert_eq!(preview.pointer("profile/name").and_then(Value::as_str), Some("Driftwood Odyssey"));

    // A ScarlettPort save inside a Wine prefix is found, and says where.
    let fake_home = savebridge_core::util::test_dir("profiles-prefix");
    let lad = fake_home.join(".wine/drive_c/users/player/AppData/Local");
    formats::by_id("scarlett").unwrap().write(&set, &Target::new("scarlett", lad.join("ScarlettPort/data/4D7F0D1E/saves")), &opts()).unwrap();
    let found = prefixes::discover_in(&fake_home, prefixes::Os::Linux);
    assert_eq!(found.len(), 1, "{found:?}");
    let hits = locations::scan_prefix(&found[0]);
    assert!(hits.iter().any(|f| f.detection.format == "scarlett" && f.origin == "ScarlettPort data (Wine: default prefix)"), "{hits:?}");

    std::env::remove_var("SAVEBRIDGE_HOME");
    savebridge_core::util::remove_test_dir(&home);
    savebridge_core::util::remove_test_dir(&work);
    savebridge_core::util::remove_test_dir(&fake_home);
}
