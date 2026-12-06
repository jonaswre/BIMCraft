//! What crosses to and from IFC beside the elements themselves: the grids, the base quantities, and where the project
//! stands on the earth. Driven as a front end drives it: commands through `Session::execute`, `save` to an `.ifc`, read
//! back by `open`; the file is looked at through its entities and their references.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::engine::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A path in the temporary folder for this test.
fn temp(name: &str) -> String {
    std::env::temp_dir().join(format!("bimcraft-ifcx-{}-{name}", std::process::id())).to_string_lossy().into_owned()
}

/// The project saved as IFC, and the file's text.
fn save_ifc(s: &mut Session, name: &str) -> (String, String) {
    let path = temp(name);
    run(s, "save", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    (path, text)
}

/// The IFC file at `path` opened as a new project.
fn open_ifc(path: &str) -> (Session, Value) {
    let mut s = Session::new();
    let reply = run(&mut s, "open", json!({"path": path}));
    (s, reply)
}

/// A STEP file's entities: `#n` to `(KIND, its arguments as written)`.
struct Step(BTreeMap<u64, (String, Vec<String>)>);

impl Step {
    fn of(text: &str) -> Step {
        let mut all = BTreeMap::new();
        for line in text.lines().filter(|l| l.starts_with('#')) {
            let (head, body) = line.split_once('=').unwrap();
            let body = body.trim_end_matches(';');
            let (kind, rest) = body.split_once('(').unwrap();
            all.insert(head[1..].parse().unwrap(), (kind.to_string(), split(&rest[..rest.len() - 1])));
        }
        Step(all)
    }

    /// The entities of kind `kind`, in the order written.
    fn all(&self, kind: &str) -> Vec<u64> {
        self.0.iter().filter(|(_, (k, _))| k == kind).map(|(n, _)| *n).collect()
    }

    fn kind(&self, n: u64) -> &str {
        &self.0[&n].0
    }

    /// Argument `i` of `#n`, as written.
    fn arg(&self, n: u64, i: usize) -> &str {
        &self.0[&n].1[i]
    }

    /// The entity argument `i` of `#n` points at.
    fn at(&self, n: u64, i: usize) -> u64 {
        reference(self.arg(n, i))
    }

    /// The entities a list argument points at.
    fn list(&self, n: u64, i: usize) -> Vec<u64> {
        let a = self.arg(n, i);
        if a == "$" {
            return Vec::new();
        }
        split(&a[1..a.len() - 1]).iter().map(|r| reference(r)).collect()
    }

    /// A real argument.
    fn real(&self, n: u64, i: usize) -> f64 {
        number(self.arg(n, i))
    }

    /// A point's coordinates.
    fn point(&self, n: u64) -> Vec<f64> {
        assert_eq!(self.kind(n), "IFCCARTESIANPOINT");
        let a = self.arg(n, 0);
        split(&a[1..a.len() - 1]).iter().map(|x| number(x)).collect()
    }

    /// The text of a string argument, without its quotes.
    fn text(&self, n: u64, i: usize) -> String {
        self.arg(n, i).trim_matches('\'').to_string()
    }

    /// The entities that point at `#n`.
    fn users(&self, n: u64) -> Vec<u64> {
        let r = format!("#{n}");
        self.0
            .iter()
            .filter(|(_, (_, args))| args.iter().any(|a| a == &r || a.starts_with('(') && split(&a[1..a.len() - 1]).contains(&r)))
            .map(|(k, _)| *k)
            .collect()
    }
}

fn reference(a: &str) -> u64 {
    a.strip_prefix('#').unwrap_or_else(|| panic!("not a reference: {a}")).parse().unwrap()
}

/// A real, typed (`IFCLENGTHMEASURE(2.)`) or not.
fn number(a: &str) -> f64 {
    let a = a.rsplit_once('(').map_or(a, |(_, x)| x.trim_end_matches(')'));
    a.parse().unwrap_or_else(|_| panic!("not a number: {a}"))
}

/// Arguments separated by commas outside brackets and strings.
fn split(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quoted) = (Vec::new(), String::new(), 0, false);
    for c in s.chars() {
        match c {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.is_empty() || !out.is_empty() {
        out.push(cur);
    }
    out
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

mod grids {
    use super::*;

    /// The grids of the sample's kind: 1 to 3 running north, A and B running east.
    fn gridded() -> Session {
        let mut s = Session::new();
        for p in [
            json!({"start": [0, -1500], "end": [0, 8500]}),
            json!({"start": [6000, -1500], "end": [6000, 8500]}),
            json!({"start": [10000, -1500], "end": [10000, 8500]}),
            json!({"start": [-1500, 0], "end": [11500, 0], "name": "A"}),
            json!({"start": [-1500, 7000], "end": [11500, 7000]}),
        ] {
            run(&mut s, "grid", p);
        }
        s
    }

    /// Each axis of grid `#g` in its list `i` (7 U, 8 V): its tag and its line's two ends in plan.
    fn axes(f: &Step, g: u64, i: usize) -> Vec<(String, [f64; 4])> {
        f.list(g, i)
            .into_iter()
            .map(|a| {
                assert_eq!(f.kind(a), "IFCGRIDAXIS");
                let line = f.at(a, 1);
                assert_eq!(f.kind(line), "IFCPOLYLINE");
                let pts = f.list(line, 0);
                assert_eq!(pts.len(), 2, "a grid line is a straight line from its start to its end");
                let (p, q) = (f.point(pts[0]), f.point(pts[1]));
                assert_eq!((p.len(), q.len()), (2, 2), "a grid axis's curve is in plan");
                (f.text(a, 0), [p[0], p[1], q[0], q[1]])
            })
            .collect()
    }

    #[test]
    fn grids_go_out_as_one_ifc_grid_with_its_axes_by_direction() {
        let mut s = gridded();
        let (_, text) = save_ifc(&mut s, "grids.ifc");
        let f = Step::of(&text);
        let grids = f.all("IFCGRID");
        assert_eq!(grids.len(), 1, "the project's grids are one IfcGrid");
        let g = grids[0];
        assert_eq!(
            axes(&f, g, 7),
            [
                ("1".to_string(), [0.0, -1500.0, 0.0, 8500.0]),
                ("2".to_string(), [6000.0, -1500.0, 6000.0, 8500.0]),
                ("3".to_string(), [10000.0, -1500.0, 10000.0, 8500.0])
            ],
            "the first grid's direction is U, each named by its tag, its line where it is"
        );
        assert_eq!(
            axes(&f, g, 8),
            [("A".to_string(), [-1500.0, 0.0, 11500.0, 0.0]), ("B".to_string(), [-1500.0, 7000.0, 11500.0, 7000.0])],
            "the grids across it are V"
        );
        assert_eq!(f.arg(g, 9), "$", "no W axes");
        assert_eq!(f.all("IFCGRIDAXIS").len(), 5);
        // Placed at the building's origin, and contained in the building, since a grid runs through every storey.
        let placement = f.at(g, 5);
        assert_eq!(f.kind(placement), "IFCLOCALPLACEMENT");
        let building = f.all("IFCBUILDING")[0];
        assert_eq!(f.at(placement, 0), f.at(building, 5), "relative to the building's placement");
        let rel = f.users(g).into_iter().find(|r| f.kind(*r) == "IFCRELCONTAINEDINSPATIALSTRUCTURE").expect("the grid is contained");
        assert_eq!(f.at(rel, 5), building);
    }

    #[test]
    fn grids_come_back_from_ifc_with_their_names_and_lines() {
        let mut s = gridded();
        let before: Vec<Value> = run(&mut s, "elements", json!({"category": "grid"}))["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| json!([g["name"], g["start"], g["end"]]))
            .collect();
        let (path, _) = save_ifc(&mut s, "grids-back.ifc");
        let (mut t, reply) = open_ifc(&path);
        let after: Vec<Value> = run(&mut t, "elements", json!({"category": "grid"}))["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| json!([g["name"], g["start"], g["end"]]))
            .collect();
        assert_eq!(after, before, "{reply}");
    }

    #[test]
    fn parallel_grids_and_a_lone_grid_still_make_a_valid_grid_and_come_back_once_each() {
        // An IfcGrid needs at least one U and one V axis.
        for lines in [vec![[[0, 0], [0, 9000]], [[5000, 0], [5000, 9000]], [[9000, 0], [9000, 9000]]], vec![[[0, 0], [0, 9000]]]] {
            let mut s = Session::new();
            for l in &lines {
                run(&mut s, "grid", json!({"start": l[0], "end": l[1]}));
            }
            let (path, text) = save_ifc(&mut s, &format!("parallel-{}.ifc", lines.len()));
            let f = Step::of(&text);
            let g = f.all("IFCGRID")[0];
            assert!(!f.list(g, 7).is_empty() && !f.list(g, 8).is_empty(), "U and V each hold an axis: {text}");
            let (mut t, _) = open_ifc(&path);
            let back = run(&mut t, "elements", json!({"category": "grid"}));
            assert_eq!(back["count"], lines.len(), "{back}");
            let names: Vec<&str> = back["elements"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap()).collect();
            let want: Vec<String> = (1..=lines.len()).map(|i| i.to_string()).collect();
            assert_eq!(names, want);
        }
    }

    #[test]
    fn a_project_without_grids_writes_no_grid() {
        let mut s = Session::new();
        run(&mut s, "wall", json!({"points": [[0, 0], [5000, 0]]}));
        let (_, text) = save_ifc(&mut s, "no-grids.ifc");
        assert!(!text.contains("IFCGRID"));
    }
}

mod quantities {
    use super::*;

    /// The base quantity set of entity `#ent`: its name and each quantity's value, as the file's units give them.
    fn qto(f: &Step, ent: u64) -> (String, BTreeMap<String, f64>) {
        let sets: Vec<u64> = f
            .all("IFCRELDEFINESBYPROPERTIES")
            .into_iter()
            .filter(|r| f.list(*r, 4).contains(&ent) && f.kind(f.at(*r, 5)) == "IFCELEMENTQUANTITY")
            .map(|r| f.at(r, 5))
            .collect();
        assert_eq!(sets.len(), 1, "one base quantity set for #{ent}");
        let set = sets[0];
        let values = f
            .list(set, 5)
            .into_iter()
            .map(|q| {
                assert!(["IFCQUANTITYLENGTH", "IFCQUANTITYAREA", "IFCQUANTITYVOLUME"].contains(&f.kind(q)), "{}", f.kind(q));
                (f.text(q, 0), f.real(q, 3))
            })
            .collect();
        (f.text(set, 2), values)
    }

    /// The entity of kind `kind` written for element `id` (its Tag).
    fn of(f: &Step, kind: &str, id: u64) -> u64 {
        let tag = format!("'{id}'");
        *f.all(kind).iter().find(|e| f.0[e].1.contains(&tag)).unwrap_or_else(|| panic!("no {kind} for {id}"))
    }

    fn check(q: &BTreeMap<String, f64>, name: &str, want: f64, tol: f64) {
        let got = q.get(name).copied().unwrap_or_else(|| panic!("no {name} in {q:?}"));
        assert!(near(got, want, tol), "{name}: {got}, not {want} ({q:?})");
    }

    fn id(v: &Value) -> u64 {
        v["id"].as_u64().or_else(|| v["ids"][0].as_u64()).unwrap()
    }

    fn element(s: &mut Session, id: u64) -> Value {
        run(s, "elements", json!({}))["elements"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap().clone()
    }

    #[test]
    fn walls_slabs_spaces_and_openings_carry_their_base_quantities() {
        // Given a 6 x 4 m box of walls up to Level 2, a door and a window in it, a floor under it and a room in it.
        let mut s = Session::new();
        let walls = run(&mut s, "wall", json!({"points": [[0, 0], [6000, 0], [6000, 4000], [0, 4000]], "closed": true}));
        let south = walls["ids"][0].as_u64().unwrap();
        let door = id(&run(&mut s, "door", json!({"at": [3000, 0]})));
        let window = id(&run(&mut s, "window", json!({"at": [6000, 2000]})));
        let floor = id(&run(&mut s, "floor", json!({"boundary": [[0, 0], [6000, 0], [6000, 4000], [0, 4000]]})));
        let room = id(&run(&mut s, "room", json!({"point": [3000, 2000], "name": "Hall"})));
        let room = element(&mut s, room);
        let (wall, d, wn, fl) = (element(&mut s, south), element(&mut s, door), element(&mut s, window), element(&mut s, floor));
        let (t, h) = (wall["thickness"].as_f64().unwrap(), wall["height"].as_f64().unwrap());
        let (dw, dh) = (d["width"].as_f64().unwrap(), d["height"].as_f64().unwrap());
        let (ww, wh) = (wn["width"].as_f64().unwrap(), wn["height"].as_f64().unwrap());
        let ft = fl["thickness"].as_f64().unwrap();

        // When it is saved as IFC.
        let (_, text) = save_ifc(&mut s, "qto.ifc");
        let f = Step::of(&text);

        // Then the south wall, 6 m along its centre line, says how long, thick and tall it is, and its areas and volumes
        // (m², m³) with and without the door's hole.
        let (name, q) = qto(&f, of(&f, "IFCWALL", south));
        assert_eq!(name, "Qto_WallBaseQuantities");
        check(&q, "Length", 6000.0, 1e-6);
        check(&q, "Width", t, 1e-6);
        check(&q, "Height", h, 1e-6);
        let side = 6.0 * h / 1000.0;
        check(&q, "GrossSideArea", side, 1e-4);
        check(&q, "NetSideArea", side - dw * dh / 1e6, 1e-4);
        check(&q, "GrossFootprintArea", 6.0 * t / 1000.0, 1e-4);
        check(&q, "GrossVolume", side * t / 1000.0, 1e-4);
        check(&q, "NetVolume", (side - dw * dh / 1e6) * t / 1000.0, 1e-4);

        // The door and the window (tagged with their marks, the only ones): their sizes and the area of their openings.
        let (name, q) = qto(&f, f.all("IFCDOOR")[0]);
        assert_eq!(name, "Qto_DoorBaseQuantities");
        check(&q, "Width", dw, 1e-6);
        check(&q, "Height", dh, 1e-6);
        check(&q, "Area", dw * dh / 1e6, 1e-6);
        let (name, q) = qto(&f, f.all("IFCWINDOW")[0]);
        assert_eq!(name, "Qto_WindowBaseQuantities");
        check(&q, "Width", ww, 1e-6);
        check(&q, "Height", wh, 1e-6);
        check(&q, "Area", ww * wh / 1e6, 1e-6);

        // The floor: its thickness, its perimeter, and its areas and volumes.
        let (name, q) = qto(&f, of(&f, "IFCSLAB", floor));
        assert_eq!(name, "Qto_SlabBaseQuantities");
        check(&q, "Width", ft, 1e-6);
        check(&q, "Perimeter", 20000.0, 1e-6);
        check(&q, "GrossArea", 24.0, 1e-6);
        check(&q, "NetArea", 24.0, 1e-6);
        check(&q, "GrossVolume", 24.0 * ft / 1000.0, 1e-6);
        check(&q, "NetVolume", 24.0 * ft / 1000.0, 1e-6);

        // The room: its area and perimeter as BIMCraft measures them (at the walls' centre lines, so here the box's 6 x 4
        // m), as tall as the storey.
        let space = f.all("IFCSPACE")[0];
        let (name, q) = qto(&f, space);
        assert_eq!(name, "Qto_SpaceBaseQuantities");
        check(&q, "NetFloorArea", room["area_m2"].as_f64().unwrap(), 0.005);
        check(&q, "GrossFloorArea", 24.0, 1e-6);
        check(&q, "NetPerimeter", 20000.0, 1e-6);
        check(&q, "GrossPerimeter", 20000.0, 1e-6);
        check(&q, "Height", 3000.0, 1e-6);
        check(&q, "GrossVolume", 72.0, 1e-6);
    }

    #[test]
    fn steel_members_carry_their_sections_true_area_not_their_boxes() {
        // Given an IPE 300 beam and an HEB 300 column from the steel catalogue.
        let mut s = Session::new();
        let beam = id(&run(&mut s, "beam", json!({"points": [[0, 0], [6000, 0]], "type": "IPE 300", "offset": 3000})));
        let column = id(&run(&mut s, "structural_column", json!({"at": [0, 3000], "type": "HEB 300"})));

        // When it is saved as IFC.
        let (_, text) = save_ifc(&mut s, "steel-qto.ifc");
        let f = Step::of(&text);

        // Then their cross-section areas (m²) are the sections' (EN 10365: IPE 300 53.81 cm², HEB 300 149.1 cm²), not the
        // boxes round them, and the beam's volume follows.
        let (name, q) = qto(&f, of(&f, "IFCBEAM", beam));
        assert_eq!(name, "Qto_BeamBaseQuantities");
        check(&q, "CrossSectionArea", 0.005381, 2e-6);
        check(&q, "GrossVolume", 0.005381 * 6.0, 2e-5);
        let (_, q) = qto(&f, of(&f, "IFCCOLUMN", column));
        check(&q, "CrossSectionArea", 0.01491, 2e-5);
    }

    #[test]
    fn columns_beams_and_roofs_carry_their_base_quantities() {
        let mut s = Session::new();
        let column = id(&run(&mut s, "structural_column", json!({"at": [0, 0]})));
        let beam = id(&run(&mut s, "beam", json!({"points": [[0, 0], [6000, 0]], "offset": 3000})));
        let roof = id(&run(
            &mut s,
            "roof",
            json!({"boundary": [[0, 0], [8000, 0], [8000, 6000], [0, 6000]], "slope": 30, "overhang": 0, "level": "Level 2"}),
        ));
        let (c, b, r) = (element(&mut s, column), element(&mut s, beam), element(&mut s, roof));
        let (_, text) = save_ifc(&mut s, "qto-structure.ifc");
        let f = Step::of(&text);

        // A column: how long, its section, and its volume.
        let (cw, cd, ch) = (c["width"].as_f64().unwrap(), c["depth"].as_f64().unwrap(), c["height"].as_f64().unwrap());
        let (name, q) = qto(&f, of(&f, "IFCCOLUMN", column));
        assert_eq!(name, "Qto_ColumnBaseQuantities");
        check(&q, "Length", ch, 1e-6);
        check(&q, "CrossSectionArea", cw * cd / 1e6, 1e-6);
        check(&q, "GrossVolume", cw * cd * ch / 1e9, 1e-6);
        check(&q, "NetVolume", cw * cd * ch / 1e9, 1e-6);

        // A beam: how long along its axis, its section, and its volume.
        let (bw, bd) = (b["width"].as_f64().unwrap(), b["depth"].as_f64().unwrap());
        let (name, q) = qto(&f, of(&f, "IFCBEAM", beam));
        assert_eq!(name, "Qto_BeamBaseQuantities");
        check(&q, "Length", 6000.0, 1e-6);
        check(&q, "CrossSectionArea", bw * bd / 1e6, 1e-6);
        check(&q, "GrossVolume", bw * bd * 6000.0 / 1e9, 1e-6);

        // A hipped roof, every slope at 30°: its area on the slope, and the area it covers in plan.
        let projected = r["area_m2"].as_f64().unwrap();
        let (name, q) = qto(&f, of(&f, "IFCROOF", roof));
        assert_eq!(name, "Qto_RoofBaseQuantities");
        check(&q, "ProjectedArea", projected, 0.01);
        check(&q, "GrossArea", projected / 30f64.to_radians().cos(), 0.02);
        check(&q, "NetArea", projected / 30f64.to_radians().cos(), 0.02);
    }

    /// The room in a 6 x 4 m box of walls on the ground floor, with a mezzanine level 400 mm above that floor: the level
    /// next above the room is not its ceiling.
    fn hall_under_a_mezzanine_level(height: f64) -> (Session, u64) {
        let mut s = Session::new();
        run(&mut s, "wall", json!({"points": [[0, 0], [6000, 0], [6000, 4000], [0, 4000]], "closed": true}));
        run(&mut s, "level", json!({"elevation": 400, "name": "Mezzanine +0.40"}));
        let room = id(&run(&mut s, "room", json!({"point": [3000, 2000], "height": height})));
        (s, room)
    }

    #[test]
    fn a_room_given_a_height_is_that_tall_in_ifc_not_up_to_the_next_level() {
        // Given a hall room 5.70 m tall, with a mezzanine level 0.40 m above its floor.
        let (mut s, room) = hall_under_a_mezzanine_level(5700.0);

        // When it is saved as IFC.
        let (path, text) = save_ifc(&mut s, "room-height.ifc");
        let f = Step::of(&text);

        // Then the space is 5.70 m tall, and its volume follows; not the 0.40 m to the mezzanine level.
        let (name, q) = qto(&f, f.all("IFCSPACE")[0]);
        assert_eq!(name, "Qto_SpaceBaseQuantities");
        check(&q, "Height", 5700.0, 1e-6);
        check(&q, "GrossVolume", 24.0 * 5.7, 1e-6);
        check(&q, "NetVolume", 24.0 * 5.7, 1e-6);

        // And the room says how tall it is, and a room schedule can show it.
        assert_eq!(element(&mut s, room)["height"], 5700.0);

        // And opened again from the IFC, the room keeps its height.
        let (mut back, _) = open_ifc(&path);
        let rooms = run(&mut back, "elements", json!({"category": "room"}));
        assert_eq!(rooms["elements"][0]["height"], 5700.0, "{rooms}");
    }

    #[test]
    fn a_rooms_height_can_be_changed_and_taken_away_again() {
        let (mut s, room) = hall_under_a_mezzanine_level(5700.0);

        // When its height is changed, the IFC follows.
        run(&mut s, "modify", json!({"id": room, "height": 4200}));
        let (_, text) = save_ifc(&mut s, "room-height-modified.ifc");
        let f = Step::of(&text);
        check(&qto(&f, f.all("IFCSPACE")[0]).1, "Height", 4200.0, 1e-6);

        // When it is taken away, the room is as tall as the distance to the next level, as before.
        run(&mut s, "modify", json!({"id": room, "height": null}));
        assert_eq!(element(&mut s, room)["height"], 400.0);
    }

    #[test]
    fn a_room_height_that_isnt_a_size_is_refused() {
        let mut s = Session::new();
        run(&mut s, "wall", json!({"points": [[0, 0], [6000, 0], [6000, 4000], [0, 4000]], "closed": true}));
        for bad in [json!(0), json!(-100), json!(1e12), json!("tall")] {
            let e = s.execute("room", &json!({"point": [3000, 2000], "height": bad})).unwrap_err();
            assert!(e.contains("height"), "{bad}: {e}");
        }
        let room = id(&run(&mut s, "room", json!({"point": [3000, 2000]})));
        let e = s.execute("modify", &json!({"id": room, "height": -1})).unwrap_err();
        assert!(e.contains("height"), "{e}");
    }

    #[test]
    fn a_room_that_isnt_enclosed_has_no_quantities_to_give() {
        let mut s = Session::new();
        let walls = run(&mut s, "wall", json!({"points": [[0, 0], [6000, 0], [6000, 4000], [0, 4000]], "closed": true}));
        run(&mut s, "room", json!({"point": [3000, 2000]}));
        run(&mut s, "delete", json!({"ids": [walls["ids"][3]]}));
        let (_, text) = save_ifc(&mut s, "qto-open-room.ifc");
        let f = Step::of(&text);
        let space = f.all("IFCSPACE")[0];
        assert!(
            f.users(space)
                .into_iter()
                .filter(|r| f.kind(*r) == "IFCRELDEFINESBYPROPERTIES")
                .all(|r| f.kind(f.at(r, 5)) != "IFCELEMENTQUANTITY"),
            "no area to measure"
        );
    }
}

mod georeference {
    use super::*;

    /// Werk 4: the model's origin at ETRS89 / UTM 32N E 568689.65 N 6003865.66, its ±0.00 at 27.575 m NHN, its +y
    /// turned 21.9° clockwise from grid north.
    fn werk4() -> Value {
        json!({
            "crs": "EPSG:25832", "geodetic_datum": "ETRS89", "vertical_datum": "DHHN2016", "map_projection": "UTM",
            "map_zone": "32N", "eastings": 568_689_650.0, "northings": 6_003_865_660.0, "orthogonal_height": 27_575.0,
            "rotation": 21.9,
        })
    }

    fn located() -> Session {
        let mut s = Session::new();
        run(&mut s, "wall", json!({"points": [[0, 0], [8000, 0]]}));
        run(&mut s, "location", werk4());
        s
    }

    #[test]
    fn location_sets_the_georeference_inspect_shows_it_and_undo_takes_it_back() {
        let mut s = Session::new();
        assert_eq!(run(&mut s, "inspect", json!({}))["georeference"], Value::Null, "a new project stands nowhere in particular");
        let reply = run(&mut s, "location", werk4());
        assert_eq!(reply["georeference"]["crs"], "EPSG:25832");
        let shown = run(&mut s, "inspect", json!({}))["georeference"].clone();
        for (k, v) in werk4().as_object().unwrap() {
            assert_eq!(&shown[k], v, "{k}");
        }
        // What isn't given is kept.
        run(&mut s, "location", json!({"latitude": 54.1753, "longitude": 9.5, "elevation": 27575}));
        let shown = run(&mut s, "inspect", json!({}))["georeference"].clone();
        assert_eq!((shown["eastings"].as_f64(), shown["latitude"].as_f64()), (Some(568_689_650.0), Some(54.1753)));
        // Asked with nothing, it says what it is.
        assert_eq!(run(&mut s, "location", json!({}))["georeference"], shown);
        run(&mut s, "undo", json!({}));
        assert_eq!(run(&mut s, "inspect", json!({}))["georeference"]["latitude"], Value::Null);
        run(&mut s, "location", json!({"clear": true}));
        assert_eq!(run(&mut s, "inspect", json!({}))["georeference"], Value::Null);
    }

    #[test]
    fn x_axis_is_another_way_to_give_the_rotation() {
        let mut s = Session::new();
        let a = 21.9f64.to_radians();
        let reply = run(&mut s, "location", json!({"crs": "EPSG:25832", "x_axis": [a.cos(), -a.sin()]}));
        assert!(near(reply["georeference"]["rotation"].as_f64().unwrap(), 21.9, 1e-9), "{reply}");
        assert!(s.execute("location", &json!({"rotation": 10, "x_axis": [1, 0]})).is_err(), "one or the other");
    }

    #[test]
    fn a_georeference_that_breaks_a_rule_is_refused_and_the_project_stays_as_it_was() {
        let mut s = located();
        for bad in [
            json!({"latitude": 91}),
            json!({"longitude": -181}),
            json!({"eastings": 1e300}),
            json!({"rotation": "north"}),
            json!({"x_axis": [0, 0]}),
            json!({"crs": 25832}),
            json!({"elevation": f64::MAX}),
            json!({"unknown": 1}),
        ] {
            assert!(s.execute("location", &bad).is_err(), "{bad}");
        }
        let mut t = Session::new();
        let err = t.execute("location", &json!({"eastings": 568_689_650.0})).unwrap_err();
        assert!(err.contains("crs"), "a map position needs its map: {err}");
        assert_eq!(run(&mut s, "inspect", json!({}))["georeference"]["eastings"], 568_689_650.0);
    }

    #[test]
    fn the_map_conversion_true_north_and_site_reference_go_out_to_ifc() {
        let mut s = located();
        run(&mut s, "location", json!({"latitude": 54.1753, "longitude": 9.5, "elevation": 27575}));
        let (_, text) = save_ifc(&mut s, "georef.ifc");
        let f = Step::of(&text);
        let conv = f.all("IFCMAPCONVERSION");
        assert_eq!(conv.len(), 1, "{text}");
        let c = conv[0];
        // From the model's context to the map, in the map's metres: the model's millimetres times 0.001.
        let ctx = f.at(c, 0);
        assert_eq!(f.kind(ctx), "IFCGEOMETRICREPRESENTATIONCONTEXT");
        assert_eq!(f.list(f.all("IFCPROJECT")[0], 7), [ctx]);
        let crs = f.at(c, 1);
        assert_eq!(f.kind(crs), "IFCPROJECTEDCRS");
        assert_eq!(
            (f.text(crs, 0), f.text(crs, 2), f.text(crs, 3), f.text(crs, 4), f.text(crs, 5)),
            ("EPSG:25832".into(), "ETRS89".into(), "DHHN2016".into(), "UTM".into(), "32N".into())
        );
        let unit = f.at(crs, 6);
        assert_eq!(f.0[&unit], ("IFCSIUNIT".to_string(), vec!["*".into(), ".LENGTHUNIT.".into(), "$".into(), ".METRE.".into()]));
        assert!(near(f.real(c, 2), 568_689.65, 1e-6) && near(f.real(c, 3), 6_003_865.66, 1e-6) && near(f.real(c, 4), 27.575, 1e-9));
        let a = 21.9f64.to_radians();
        assert!(near(f.real(c, 5), a.cos(), 1e-9) && near(f.real(c, 6), -a.sin(), 1e-9), "its +x runs east, a little south");
        assert!(near(f.real(c, 7), 0.001, 1e-12));
        // True north: grid north, 21.9° to the left of the model's +y.
        let north = f.at(ctx, 5);
        let n = f.arg(north, 0);
        let n: Vec<f64> = split(&n[1..n.len() - 1]).iter().map(|x| number(x)).collect();
        assert!(near(n[0], -a.sin(), 1e-9) && near(n[1], a.cos(), 1e-9), "{n:?}");
        // The site's latitude, longitude and elevation.
        let site = f.all("IFCSITE")[0];
        assert_eq!(f.arg(site, 9), "(54,10,31,80000)");
        assert_eq!(f.arg(site, 10), "(9,30,0,0)");
        assert!(near(f.real(site, 11), 27575.0, 1e-9));
    }

    #[test]
    fn a_true_north_of_its_own_goes_out_as_the_contexts_true_north() {
        let mut s = located();
        run(&mut s, "location", json!({"true_north": 20.5}));
        let (_, text) = save_ifc(&mut s, "true-north.ifc");
        let f = Step::of(&text);
        let ctx = f.at(f.all("IFCMAPCONVERSION")[0], 0);
        let n = f.arg(f.at(ctx, 5), 0).to_string();
        let n: Vec<f64> = split(&n[1..n.len() - 1]).iter().map(|x| number(x)).collect();
        let a = 20.5f64.to_radians();
        assert!(near(n[0], -a.sin(), 1e-9) && near(n[1], a.cos(), 1e-9), "{n:?}");
    }

    #[test]
    fn a_project_that_stands_nowhere_writes_no_map_conversion() {
        let mut s = Session::new();
        let (_, text) = save_ifc(&mut s, "nowhere.ifc");
        assert!(!text.contains("IFCMAPCONVERSION") && !text.contains("IFCPROJECTEDCRS"));
        let f = Step::of(&text);
        assert_eq!(f.arg(f.all("IFCGEOMETRICREPRESENTATIONCONTEXT")[0], 5), "$");
        // Only latitude and longitude: the site's, with no map.
        run(&mut s, "location", json!({"latitude": -23.5, "longitude": -46.625}));
        let (_, text) = save_ifc(&mut s, "latlong.ifc");
        let f = Step::of(&text);
        assert!(!text.contains("IFCMAPCONVERSION"));
        let site = f.all("IFCSITE")[0];
        assert_eq!((f.arg(site, 9), f.arg(site, 10)), ("(-23,-30,0,0)", "(-46,-37,-30,0)"));
    }

    #[test]
    fn the_georeference_comes_back_from_ifc_and_from_a_project_file() {
        let mut s = located();
        run(&mut s, "location", json!({"latitude": 54.1753, "longitude": 9.5, "elevation": 27575, "true_north": 20.5}));
        let want = run(&mut s, "inspect", json!({}))["georeference"].clone();
        let (path, _) = save_ifc(&mut s, "georef-back.ifc");
        let (mut t, _) = open_ifc(&path);
        let back = run(&mut t, "inspect", json!({}))["georeference"].clone();
        for (k, v) in want.as_object().unwrap() {
            match v.as_f64() {
                Some(x) => assert!(near(back[k].as_f64().unwrap_or(f64::NAN), x, 1e-6), "{k}: {} not {x}", back[k]),
                None => assert_eq!(&back[k], v, "{k}"),
            }
        }
        // Grid north standing for true north stays so.
        let mut s = located();
        let (path, _) = save_ifc(&mut s, "georef-grid-north.ifc");
        let (mut t, _) = open_ifc(&path);
        assert_eq!(run(&mut t, "inspect", json!({}))["georeference"]["true_north"], Value::Null);
        // A project file holds it.
        let file = temp("georef.bimcraft");
        let mut s = located();
        run(&mut s, "save", json!({"path": file}));
        let mut t = Session::new();
        let reply = run(&mut t, "open", json!({"path": file}));
        assert_eq!(reply.get("left_out"), None, "{reply}");
        assert_eq!(run(&mut t, "inspect", json!({}))["georeference"], run(&mut s, "inspect", json!({}))["georeference"]);
    }

    #[test]
    fn a_scan_in_map_coordinates_is_placed_by_the_georeference() {
        // A scan of 4 points round E 568700.65 N 6003875.66, 3 m over ±0.00, in metres.
        let path = temp("map-scan.xyz");
        let (e, n, h) = (568_700.65, 6_003_875.66, 30.575);
        let pts: Vec<String> = [(-1.0, -1.0, -0.5), (1.0, -1.0, 0.5), (1.0, 1.0, -0.5), (-1.0, 1.0, 0.5)]
            .iter()
            .map(|(x, y, z)| format!("{} {} {}", e + x, n + y, h + z))
            .collect();
        std::fs::write(&path, pts.join("\n")).unwrap();
        let mut s = Session::new();
        let err = s.execute("point_cloud", &json!({"path": path, "origin": "map"})).unwrap_err();
        assert!(err.contains("location"), "no georeference to place it by: {err}");
        run(&mut s, "location", werk4());
        let pc = run(&mut s, "point_cloud", json!({"path": path, "origin": "map"}));
        let el = run(&mut s, "elements", json!({"category": "pointcloud"}))["elements"][0].clone();
        // 11 m east and 10 m north of the origin on the map, in the model turned 21.9° back.
        let a = 21.9f64.to_radians();
        let (dx, dy) = (11_000.0, 10_000.0);
        let want = (dx * a.cos() - dy * a.sin(), dx * a.sin() + dy * a.cos());
        let at = &el["at"];
        assert!(near(at[0].as_f64().unwrap(), want.0, 1.0) && near(at[1].as_f64().unwrap(), want.1, 1.0), "{el} {pc}");
        assert!(near(el["offset"].as_f64().unwrap(), 3000.0, 1.0), "{el}");
        assert!(near(el["angle"].as_f64().unwrap(), 21.9, 1e-9), "{el}");
    }
}
