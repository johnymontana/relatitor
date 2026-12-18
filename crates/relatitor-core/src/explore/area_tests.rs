use super::*;
use crate::explore::filter::{Filter, Output, compile};

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn view() -> Viewport {
    let mut v = Viewport::new(800., 600.);
    v.fit(GeoBox::new(-40., 20., 40., 70.), 20.);
    v
}

fn a_box() -> Shape {
    Shape::Box(GeoBox::new(-30., 30., 40., 70.))
}

#[test]
fn map_accessibility_coordinates_follow_the_shared_filter_rules() {
    assert_eq!(
        MapTool::Box.coordinates("130, -40, -70, 50").unwrap(),
        Shape::Box(GeoBox::new(130., -40., -70., 50.))
    );
    assert_eq!(
        MapTool::Circle.coordinates("-9.14,38.72,3000").unwrap(),
        Shape::Circle {
            centre: LonLat::new(-9.14, 38.72),
            metres: 3000.
        }
    );
    assert_eq!(
        MapTool::Polygon
            .coordinates("179,0, -179,0, 179,5")
            .unwrap(),
        Shape::Polygon(vec![
            LonLat::new(179., 0.),
            LonLat::new(-179., 0.),
            LonLat::new(179., 5.)
        ])
    );
    for (tool, text) in [
        (MapTool::Select, "1,2,3,4"),
        (MapTool::Box, "1,2,3"),
        (MapTool::Box, "0,2,1,1"),
        (MapTool::Box, "181,0,1,1"),
        (MapTool::Circle, "0,91,3"),
        (MapTool::Circle, "0,0,-1"),
        (MapTool::Circle, "0,0,inf"),
        (MapTool::Circle, "0,0,NaN"),
        (MapTool::Polygon, "0,1,2,3"),
        (MapTool::Polygon, "0,1,2,3,4"),
        (MapTool::Polygon, "0,0,3,0,0,3,4"),
        (MapTool::Polygon, "0,0,3,3,0,3,3,0"),
        (MapTool::Polygon, "0,1,2,3,4,x"),
    ] {
        assert!(tool.coordinates(text).is_err(), "{tool:?} {text}");
    }
}

#[test]
fn a_drag_gives_the_box_between_its_corners() {
    let b = box_from_corners(LonLat::new(40., 30.), LonLat::new(-30., 70.), false);
    assert_eq!(b, GeoBox::new(-30., 30., 40., 70.));
    // Latitudes beyond the poles are clamped.
    let b = box_from_corners(LonLat::new(0., 95.), LonLat::new(10., -100.), false);
    assert_eq!(b, GeoBox::new(0., -90., 10., 90.));
}

#[test]
fn a_drag_over_the_antimeridian_crosses_it() {
    let b = box_from_corners(LonLat::new(130., -40.), LonLat::new(-70., 50.), true);
    assert_eq!(b, GeoBox::new(130., -40., -70., 50.));
    assert!(b.crosses_antimeridian());
    // From unwrapped longitudes: 130 east to 290 east is 130 to -70.
    let b = box_from_drag(LonLat::new(130., -40.), LonLat::new(290., 50.));
    assert_eq!(b, GeoBox::new(130., -40., -70., 50.));
    // Dragged west from the copy to the west: -230 is 130.
    let b = box_from_drag(LonLat::new(-70., 50.), LonLat::new(-230., -40.));
    assert_eq!(b, GeoBox::new(130., -40., -70., 50.));
    // Within the middle copy nothing crosses.
    let b = box_from_drag(LonLat::new(-30., 30.), LonLat::new(40., 70.));
    assert_eq!(b, GeoBox::new(-30., 30., 40., 70.));
    // An east edge on 180 stays at 180.
    let b = box_from_drag(LonLat::new(100., 0.), LonLat::new(180., 10.));
    assert_eq!(b, GeoBox::new(100., 0., 180., 10.));
}

#[test]
fn a_drag_wider_than_the_world_gives_the_full_width() {
    let b = box_from_drag(LonLat::new(-200., 0.), LonLat::new(200., 10.));
    assert_eq!(b, GeoBox::new(-180., 0., 180., 10.));
}

#[test]
fn a_circle_has_its_radius_in_metres() {
    // One degree of latitude is about 111.2 km on the mean sphere.
    let Shape::Circle { centre, metres } =
        circle_from(LonLat::new(-9.14, 38.72), LonLat::new(-9.14, 39.72))
    else {
        panic!("a circle");
    };
    assert_eq!(centre, LonLat::new(-9.14, 38.72));
    assert!(close(metres, 111_195., 10.), "{metres}");
    // The same as the haversine distance.
    let edge = LonLat::new(2.35, 48.86);
    let Shape::Circle { metres, .. } = circle_from(LonLat::new(-9.14, 38.72), edge) else {
        panic!("a circle");
    };
    assert_eq!(metres, distance_m(LonLat::new(-9.14, 38.72), edge));
}

#[test]
fn a_box_has_nine_handles_and_a_circle_two() {
    let v = view();
    let hs = handles(&a_box(), &v);
    assert_eq!(hs.len(), 9);
    let (tl, br) = v.box_to_screen(GeoBox::new(-30., 30., 40., 70.));
    assert_eq!(hs[0], (Handle::Corner(0), tl));
    assert_eq!(hs[2], (Handle::Corner(2), br));
    assert_eq!(
        hs[8],
        (
            Handle::Move,
            ScreenPoint::new((tl.x + br.x) / 2., (tl.y + br.y) / 2.)
        )
    );
    let circle = Shape::Circle {
        centre: LonLat::new(0., 45.),
        metres: 500_000.,
    };
    let hs = handles(&circle, &v);
    assert_eq!(hs.len(), 2);
    assert_eq!(hs[0].0, Handle::Move);
    assert_eq!(hs[1].0, Handle::Radius);
    // The radius handle is due east of the middle.
    assert!(hs[1].1.x > hs[0].1.x);
    assert!(close(hs[1].1.y, hs[0].1.y, 2.));
}

#[test]
fn the_pointer_takes_the_nearest_handle_within_the_slop() {
    let v = view();
    let shape = a_box();
    let (tl, br) = v.box_to_screen(GeoBox::new(-30., 30., 40., 70.));
    let near_tl = ScreenPoint::new(tl.x + 3., tl.y - 4.);
    assert_eq!(hit_handle(&shape, &v, near_tl), Some(Handle::Corner(0)));
    let near_se = ScreenPoint::new(br.x - 5., br.y + 5.);
    assert_eq!(hit_handle(&shape, &v, near_se), Some(Handle::Corner(2)));
    let on_north = ScreenPoint::new((tl.x + br.x) / 2., tl.y + 2.);
    assert_eq!(hit_handle(&shape, &v, on_north), Some(Handle::Edge(0)));
    // Inside, away from the handles: move.
    let inside = ScreenPoint::new(tl.x + 40., tl.y + 40.);
    assert_eq!(hit_handle(&shape, &v, inside), Some(Handle::Move));
    // Outside, beyond the slop: nothing.
    let outside = ScreenPoint::new(tl.x - HANDLE_SLOP - 1., tl.y - HANDLE_SLOP - 1.);
    assert_eq!(hit_handle(&shape, &v, outside), None);

    let circle = Shape::Circle {
        centre: LonLat::new(0., 45.),
        metres: 500_000.,
    };
    let hs = handles(&circle, &v);
    let edge = hs[1].1;
    assert_eq!(
        hit_handle(&circle, &v, ScreenPoint::new(edge.x + 2., edge.y)),
        Some(Handle::Radius)
    );
    assert_eq!(hit_handle(&circle, &v, hs[0].1), Some(Handle::Move));
    assert_eq!(
        hit_handle(&circle, &v, ScreenPoint::new(edge.x + 30., edge.y)),
        None
    );
}

#[test]
fn dragging_a_corner_resizes_the_box() {
    let shape = a_box();
    let moved = drag_handle(
        &shape,
        Handle::Corner(2),
        LonLat::new(40., 30.),
        LonLat::new(50., 20.),
    );
    assert_eq!(moved, Shape::Box(GeoBox::new(-30., 20., 50., 70.)));
    // Past the opposite corner the box turns over.
    let flipped = drag_handle(
        &shape,
        Handle::Corner(2),
        LonLat::new(40., 30.),
        LonLat::new(-40., 80.),
    );
    assert_eq!(flipped, Shape::Box(GeoBox::new(-40., 70., -30., 80.)));
    // An edge moves one side only.
    let north = drag_handle(
        &shape,
        Handle::Edge(0),
        LonLat::new(5., 70.),
        LonLat::new(25., 60.),
    );
    assert_eq!(north, Shape::Box(GeoBox::new(-30., 30., 40., 60.)));
    let west = drag_handle(
        &shape,
        Handle::Edge(3),
        LonLat::new(-30., 50.),
        LonLat::new(-20., 10.),
    );
    assert_eq!(west, Shape::Box(GeoBox::new(-20., 30., 40., 70.)));
}

#[test]
fn dragging_an_east_edge_past_180_crosses_the_antimeridian() {
    let shape = Shape::Box(GeoBox::new(150., -10., 170., 10.));
    // The pointer is at -170, which is 190 on the copy east of the box.
    let moved = drag_handle(
        &shape,
        Handle::Edge(1),
        LonLat::new(170., 0.),
        LonLat::new(-170., 0.),
    );
    assert_eq!(moved, Shape::Box(GeoBox::new(150., -10., -170., 10.)));
    // And dragging it back undoes it.
    let back = drag_handle(
        &moved,
        Handle::Edge(1),
        LonLat::new(-170., 0.),
        LonLat::new(170., 0.),
    );
    assert_eq!(back, shape);
}

#[test]
fn moving_a_box_keeps_its_size_and_stays_between_the_poles() {
    let shape = a_box();
    let moved = drag_handle(
        &shape,
        Handle::Move,
        LonLat::new(0., 50.),
        LonLat::new(10., 40.),
    );
    assert_eq!(moved, Shape::Box(GeoBox::new(-20., 20., 50., 60.)));
    let high = drag_handle(
        &shape,
        Handle::Move,
        LonLat::new(0., 50.),
        LonLat::new(0., 85.),
    );
    assert_eq!(high, Shape::Box(GeoBox::new(-30., 50., 40., 90.)));
    // Moved over the antimeridian it crosses it.
    let east = Shape::Box(GeoBox::new(160., 0., 170., 10.));
    let over = drag_handle(
        &east,
        Handle::Move,
        LonLat::new(165., 5.),
        LonLat::new(180., 5.),
    );
    assert_eq!(over, Shape::Box(GeoBox::new(175., 0., -175., 10.)));
    // An east edge that lands on 180 stays at 180.
    let edge = drag_handle(
        &east,
        Handle::Move,
        LonLat::new(165., 5.),
        LonLat::new(175., 5.),
    );
    assert_eq!(edge, Shape::Box(GeoBox::new(170., 0., 180., 10.)));
}

#[test]
fn a_circle_moves_and_resizes() {
    let circle = Shape::Circle {
        centre: LonLat::new(0., 45.),
        metres: 500_000.,
    };
    let moved = drag_handle(
        &circle,
        Handle::Move,
        LonLat::new(1., 45.),
        LonLat::new(3., 44.),
    );
    assert_eq!(
        moved,
        Shape::Circle {
            centre: LonLat::new(2., 44.),
            metres: 500_000.,
        }
    );
    let to = LonLat::new(0., 47.);
    let resized = drag_handle(&circle, Handle::Radius, LonLat::new(5., 45.), to);
    assert_eq!(
        resized,
        Shape::Circle {
            centre: LonLat::new(0., 45.),
            metres: distance_m(LonLat::new(0., 45.), to),
        }
    );
    // A corner means nothing to a circle.
    assert_eq!(drag_handle(&circle, Handle::Corner(0), to, to), circle);
}

#[test]
fn a_shape_round_trips_through_the_area_filter() {
    let shapes = [
        a_box(),
        Shape::Box(GeoBox::new(130., -40., -70., 50.)),
        Shape::Circle {
            centre: LonLat::new(-9.14, 38.72),
            metres: 3_000_000.,
        },
    ];
    for shape in shapes {
        let area = area_filter(&shape, "location");
        assert_eq!(area_property(&area), "location");
        assert_eq!(shape_of(&area), Some(shape));
    }
    let polygon = AreaFilter::Polygon {
        property: "location".into(),
        ring: vec![(0., 0.), (1., 0.), (0., 1.)],
    };
    assert_eq!(
        area_filter(&shape_of(&polygon).unwrap(), "location"),
        polygon
    );
}

#[test]
fn a_box_becomes_within_bbox_and_a_circle_distance() {
    let filter = |shape: &Shape| Filter {
        area: Some(area_filter(shape, "location")),
        ..Filter::label("Place")
    };
    let boxed = compile(&filter(&a_box()), &Output::Count).unwrap();
    assert!(boxed.statement.contains("point.withinBBox"));
    let circle = Shape::Circle {
        centre: LonLat::new(-9.14, 38.72),
        metres: 3_000_000.,
    };
    let compiled = compile(&filter(&circle), &Output::Count).unwrap();
    assert!(compiled.statement.contains("point.distance"));
    assert_eq!(
        compiled.params.get("metres"),
        Some(&crate::result::Value::Float(3_000_000.))
    );
    assert_eq!(
        engine_words(&area_filter(&a_box(), "location")),
        "The search ran in the engine (point.withinBBox)."
    );
    assert_eq!(
        engine_words(&area_filter(&circle, "location")),
        "The search ran in the engine (point.distance)."
    );
}
