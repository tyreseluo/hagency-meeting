use hagency_remote_desktop::ViewportTransform;
#[test]
fn pinch_anchor_and_bounds() {
    let mut v = ViewportTransform::default();
    v.pinch((0.5, 0.5), (0.25, 0.75), 2.);
    assert_eq!(v.to_remote(0.25, 0.75), (0.5, 0.5));
    assert_eq!(v.to_view((0.5, 0.5)), (0.25, 0.75));
    v.center_on((1., 0.), 10.);
    assert_eq!(v.zoom, 5.);
    assert_eq!(v.to_remote(2., -1.), (1., 0.));
    v.center_on((0.2, 0.2), 0.1);
    assert_eq!(v, ViewportTransform::default());
}
#[test]
fn relative_cursor_scales_and_pans_at_edge() {
    let mut v = ViewportTransform::default();
    v.center_on((0.5, 0.5), 2.);
    let p = v.trackpad((0.5, 0.5), 0.25, -0.125);
    assert_eq!(p, (0.625, 0.4375));
    let p = v.trackpad(p, 1., -1.);
    assert_eq!(p, (1., 0.));
    assert_eq!(v.to_view(p), (1., 0.));
}
