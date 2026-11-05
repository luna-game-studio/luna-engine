use super::*;
use crate::layers::CollisionGroup;
use crate::stream::StreamReader;

#[test]
fn shared_materials_are_written_once_and_restored_shared() {
    let red: MaterialRef = Arc::new(PhysicsMaterialSimple::new("Red", [255, 0, 0, 255]));
    let blue: MaterialRef = Arc::new(PhysicsMaterialSimple::new("Blue", [0, 0, 255, 255]));
    let list = vec![
        Some(red.clone()),
        None,
        Some(blue),
        Some(red),
        Some(default_material().clone()),
    ];
    let mut out = Vec::new();
    let mut map = MaterialToIdMap::new();
    save_material_list(&mut out, &list, &mut map);
    assert_eq!(map.len(), 2);

    let mut inp = StreamReader::new(&out);
    let mut ids = IdToMaterialMap::new();
    let restored = restore_material_list(&mut inp, &mut ids).unwrap();
    assert!(inp.is_eof());
    assert_eq!(restored.len(), 5);
    assert_eq!(restored[0].as_ref().unwrap().debug_name(), "Red");
    assert_eq!(
        restored[0].as_ref().unwrap().debug_color(),
        [255, 0, 0, 255]
    );
    assert!(restored[1].is_none());
    assert_eq!(restored[2].as_ref().unwrap().debug_name(), "Blue");
    assert!(Arc::ptr_eq(
        restored[0].as_ref().unwrap(),
        restored[3].as_ref().unwrap()
    ));
    // The shared default material comes back as none, which shapes resolve to the default.
    assert!(restored[4].is_none());
}

#[derive(Debug)]
struct Unregistered;
impl PhysicsMaterial for Unregistered {}

#[derive(Debug)]
struct Gravel(f32);
impl PhysicsMaterial for Gravel {
    fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.0);
    }
}

#[test]
fn user_materials_restore_through_their_registered_function() {
    let mut out = Vec::new();
    save_material(&Unregistered, &mut out);
    assert!(
        restore_material(&mut StreamReader::new(&out))
            .unwrap_err()
            .0
            .contains("Unknown material type")
    );

    register_material_type::<Gravel>(|inp| Ok(Arc::new(Gravel(inp.read_value()))));
    let mut out = Vec::new();
    save_material(&Gravel(0.7), &mut out);
    let m = restore_material(&mut StreamReader::new(&out)).unwrap();
    assert_eq!(
        (m.as_ref() as &dyn std::any::Any)
            .downcast_ref::<Gravel>()
            .unwrap()
            .0,
        0.7
    );
}

#[test]
fn group_filter_table_round_trips_with_its_disabled_pairs() {
    let mut table = GroupFilterTable::new(10);
    table.disable_collision(0, 1);
    table.disable_collision(7, 9);
    let filter: Arc<dyn GroupFilter> = Arc::new(table);
    let mut out = Vec::new();
    let mut map = GroupFilterToIdMap::new();
    save_group_filter_reference(&mut out, Some(&filter), &mut map);
    save_group_filter_reference(&mut out, Some(&filter), &mut map);
    save_group_filter_reference(&mut out, None, &mut map);

    let mut inp = StreamReader::new(&out);
    let mut ids = IdToGroupFilterMap::new();
    let a = restore_group_filter_reference(&mut inp, &mut ids)
        .unwrap()
        .unwrap();
    let b = restore_group_filter_reference(&mut inp, &mut ids)
        .unwrap()
        .unwrap();
    assert!(
        restore_group_filter_reference(&mut inp, &mut ids)
            .unwrap()
            .is_none()
    );
    assert!(Arc::ptr_eq(&a, &b) && inp.is_eof());
    let group = |sub| CollisionGroup::new(Some(a.clone()), 3, sub);
    assert!(!group(0).can_collide(&group(1)));
    assert!(!group(9).can_collide(&group(7)));
    assert!(group(1).can_collide(&group(2)));
    assert_eq!(format!("{a:?}"), format!("{filter:?}"));
}

#[test]
fn corrupt_group_filter_table_is_rejected() {
    let mut out = Vec::new();
    save_group_filter(&GroupFilterTable::new(10), &mut out);
    // Claim 1000 sub groups for the 6 bytes of 10.
    let name_len = 4 + std::any::type_name::<GroupFilterTable>().len();
    out[name_len..name_len + 4].copy_from_slice(&1000u32.to_le_bytes());
    assert!(restore_group_filter(&mut StreamReader::new(&out)).is_err());
}

#[test]
fn hermite_path_round_trips() {
    let mut path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::ZERO, Vec3A::X, Vec3A::Y);
    path.add_point(Vec3A::new(1.0, 2.0, 3.0), Vec3A::Z, Vec3A::X);
    path.add_point(Vec3A::new(4.0, 0.0, 1.0), Vec3A::Y, Vec3A::Z);
    path.set_is_looping(true);
    let mut out = Vec::new();
    save_path(&path, &mut out);
    let restored = restore_path(&mut StreamReader::new(&out)).unwrap();
    assert_eq!(format!("{restored:?}"), format!("{path:?}"));
    assert!(restored.is_looping());
    assert!(restore_path(&mut StreamReader::new(&out[..out.len() - 1])).is_err());
}

#[test]
fn object_ids_out_of_sequence_are_rejected() {
    let mut out = Vec::new();
    (&mut out as &mut dyn StreamOut).write(&5u32);
    let mut ids = IdToMaterialMap::new();
    assert!(restore_material_reference(&mut StreamReader::new(&out), &mut ids).is_err());
}
