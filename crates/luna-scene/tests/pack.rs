//! The pack: entries by id and path, written index-last and read with bounds checks.

use luna_scene::{Pack, PackEntry, write_pack};

fn entries() -> Vec<PackEntry> {
    let entry = |id, kind: &str, path: &str, data: &[u8]| PackEntry {
        id,
        kind: kind.into(),
        path: path.into(),
        data: data.to_vec(),
    };
    vec![
        entry(7, "scene", "scenes/main.luna", b"main scene"),
        entry(0, "raw", "fonts/LICENSE.txt", b"license"),
        entry(3, "import", "a.png", b"pixels"),
        entry(0, "project", "project.luna", b"[project]\n"),
    ]
}

#[test]
fn a_pack_round_trips_and_finds_assets_by_id_and_path() {
    let bytes = write_pack(entries());
    assert_eq!(&bytes[..8], b"LUNAPACK");
    let pack = Pack::read(bytes).unwrap();
    let main = pack.get(7).unwrap();
    assert_eq!((main.kind, main.path, main.data), ("scene", "scenes/main.luna", &b"main scene"[..]));
    assert_eq!(pack.get(3).unwrap().data, b"pixels");
    assert!(pack.get(5).is_none());
    assert_eq!(pack.get_path("a.png").unwrap().id, 3);
    let raw = pack.get_path("fonts/LICENSE.txt").unwrap();
    assert_eq!((raw.id, raw.kind, raw.data), (0, "raw", &b"license"[..]));
    assert_eq!(pack.get_path("project.luna").unwrap().data, b"[project]\n");
    assert!(pack.get_path("b.png").is_none());
    let order: Vec<(u64, &str)> = pack.entries().map(|e| (e.id, e.path)).collect();
    assert_eq!(
        order,
        [
            (0, "fonts/LICENSE.txt"),
            (0, "project.luna"),
            (3, "a.png"),
            (7, "scenes/main.luna")
        ],
        "sorted by id, then path"
    );
}

#[test]
fn a_truncated_or_malformed_pack_is_refused() {
    let bytes = write_pack(entries());
    for n in 0..bytes.len() {
        assert!(Pack::read(bytes[..n].to_vec()).is_err(), "cut at {n}");
    }
    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    assert!(Pack::read(bad_magic).is_err());
    let mut bad_format = bytes.clone();
    bad_format[8] = 2;
    assert!(Pack::read(bad_format).is_err());
    // The trailer names an index offset past the end.
    let mut bad_index = bytes.clone();
    let n = bad_index.len();
    bad_index[n - 8..].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Pack::read(bad_index).is_err());
    // Every byte of the index and strings flipped in turn: refused, or still in bounds.
    let index = u64::from_le_bytes(bytes[n - 8..].try_into().unwrap()) as usize;
    for i in index..n - 8 {
        let mut b = bytes.clone();
        b[i] ^= 0xff;
        if let Ok(pack) = Pack::read(b) {
            for e in pack.entries() {
                assert!(e.data.len() <= n);
            }
        }
    }
}
