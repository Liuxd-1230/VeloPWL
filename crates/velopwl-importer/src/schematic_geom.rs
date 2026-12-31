//! Shared schematic geometry: grid snap, orientation, bounding boxes, placement, routing.

use velopwl_ir::ElementLayout;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pt {
    pub x: i32,
    pub y: i32,
}

impl Pt {
    pub fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BBox {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl BBox {
    pub fn from_corners(ax: i32, ay: i32, bx: i32, by: i32) -> Self {
        Self {
            x1: ax.min(bx),
            y1: ay.min(by),
            x2: ax.max(bx),
            y2: ay.max(by),
        }
    }

    pub fn inflate(self, m: i32) -> Self {
        Self {
            x1: self.x1 - m,
            y1: self.y1 - m,
            x2: self.x2 + m,
            y2: self.y2 + m,
        }
    }

    pub fn overlaps(self, other: BBox) -> bool {
        self.x1 < other.x2 && self.x2 > other.x1 && self.y1 < other.y2 && self.y2 > other.y1
    }

    pub fn width(self) -> i32 {
        (self.x2 - self.x1).max(1)
    }

    pub fn height(self) -> i32 {
        (self.y2 - self.y1).max(1)
    }

    pub fn union(self, other: BBox) -> Self {
        Self {
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
            x2: self.x2.max(other.x2),
            y2: self.y2.max(other.y2),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WireSeg {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl WireSeg {
    pub fn ortho(a: Pt, b: Pt) -> Option<Self> {
        if a.x == b.x && a.y == b.y {
            return None;
        }
        if a.x == b.x || a.y == b.y {
            Some(Self {
                x1: a.x,
                y1: a.y,
                x2: b.x,
                y2: b.y,
            })
        } else {
            None
        }
    }
}

pub fn snap_to(v: i32, grid: i32) -> i32 {
    let g = grid.max(1);
    ((v as f64 / g as f64).round() as i32) * g
}

pub fn snap_f64(v: f64, grid: i32) -> i32 {
    snap_to(v.round() as i32, grid)
}

/// Clockwise rotation / optional X-mirror. Matches LTspice R/M and SIMetrix N/M
/// with Y increasing downward: R90/N90 maps `(px, py) -> (-py, px)`.
pub fn transform_offset(orient: &str, px: i32, py: i32) -> (i32, i32) {
    let o = orient.trim().to_ascii_uppercase();
    let mirrored = o.starts_with('M');
    let deg: i32 = o.trim_start_matches(['N', 'M', 'R']).parse().unwrap_or(0);
    let mx = if mirrored { -px } else { px };
    let my = py;
    match ((deg % 360) + 360) % 360 {
        90 => (-my, mx),
        180 => (-mx, -my),
        270 => (my, -mx),
        _ => (mx, my),
    }
}

pub fn transform_pin(ix: i32, iy: i32, orient: &str, px: i32, py: i32) -> Pt {
    let (rx, ry) = transform_offset(orient, px, py);
    Pt::new(ix + rx, iy + ry)
}

pub fn transform_bbox(ix: i32, iy: i32, orient: &str, local: BBox) -> BBox {
    let corners = [
        transform_pin(ix, iy, orient, local.x1, local.y1),
        transform_pin(ix, iy, orient, local.x1, local.y2),
        transform_pin(ix, iy, orient, local.x2, local.y1),
        transform_pin(ix, iy, orient, local.x2, local.y2),
    ];
    let mut b = BBox::from_corners(corners[0].x, corners[0].y, corners[0].x, corners[0].y);
    for c in &corners[1..] {
        b = b.union(BBox::from_corners(c.x, c.y, c.x, c.y));
    }
    b
}

pub fn ltspice_orient(layout: Option<&ElementLayout>) -> String {
    let rot = layout.map(|l| l.rot).unwrap_or(0);
    let rot = ((rot % 360) + 360) % 360;
    let flip = layout.map(|l| l.flip_x).unwrap_or(false);
    if flip {
        format!("M{rot}")
    } else {
        format!("R{rot}")
    }
}

pub fn simplis_orient(layout: Option<&ElementLayout>) -> String {
    let rot = layout.map(|l| l.rot).unwrap_or(0);
    let rot = ((rot % 360) + 360) % 360;
    let flip = layout.map(|l| l.flip_x).unwrap_or(false);
    if flip {
        format!("M{rot}")
    } else {
        format!("N{rot}")
    }
}

pub fn is_ground_net(net: &str, gnd: &str) -> bool {
    net == gnd || net.eq_ignore_ascii_case("gnd") || net == "0"
}

/// Collision-free row placer. Preferred `(x, y)` is treated as a hint only.
pub struct Placer {
    pub grid: i32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub max_x: i32,
    pub gutter: i32,
    cursor_x: i32,
    cursor_y: i32,
    row_h: i32,
    occupied: Vec<BBox>,
}

impl Placer {
    pub fn new(grid: i32, origin_x: i32, origin_y: i32, max_x: i32, gutter: i32) -> Self {
        Self {
            grid,
            origin_x,
            origin_y,
            max_x,
            gutter,
            cursor_x: origin_x,
            cursor_y: origin_y,
            row_h: 0,
            occupied: Vec::new(),
        }
    }

    pub fn occupied(&self) -> &[BBox] {
        &self.occupied
    }

    pub fn reserve(&mut self, bbox: BBox) {
        self.occupied.push(bbox.inflate(self.gutter / 4));
    }

    fn collides(&self, bbox: BBox) -> bool {
        self.occupied.iter().any(|o| o.overlaps(bbox))
    }

    /// Place a local keep-out at a free origin so the transformed box does not overlap.
    pub fn place(&mut self, local: BBox, orient: &str) -> (i32, i32, BBox) {
        let probe = transform_bbox(0, 0, orient, local);
        let w = snap_to(probe.width() + self.gutter, self.grid).max(self.grid);
        let h = snap_to(probe.height() + self.gutter, self.grid).max(self.grid);

        for _ in 0..10_000 {
            if self.cursor_x + w > self.max_x && self.cursor_x > self.origin_x {
                self.cursor_x = self.origin_x;
                self.cursor_y = snap_to(self.cursor_y + self.row_h.max(h), self.grid);
                self.row_h = 0;
            }
            let x = snap_to(self.cursor_x - probe.x1, self.grid);
            let y = snap_to(self.cursor_y - probe.y1, self.grid);
            let world = transform_bbox(x, y, orient, local).inflate(self.grid);
            if !self.collides(world) {
                self.reserve(world);
                self.cursor_x = snap_to(self.cursor_x + w, self.grid);
                self.row_h = self.row_h.max(h);
                return (x, y, world);
            }
            self.cursor_x = snap_to(self.cursor_x + self.grid, self.grid);
        }
        let x = snap_to(self.cursor_x - probe.x1, self.grid);
        let y = snap_to(self.cursor_y - probe.y1, self.grid);
        let world = transform_bbox(x, y, orient, local).inflate(self.grid);
        self.reserve(world);
        (x, y, world)
    }

    /// Find a free origin for a derived instance near `(hint_x, hint_y)`.
    pub fn place_near(&mut self, local: BBox, orient: &str, hint_x: i32, hint_y: i32) -> (i32, i32, BBox) {
        let probe = transform_bbox(0, 0, orient, local);
        let mut x = snap_to(hint_x - probe.x1, self.grid);
        let mut y = snap_to(hint_y - probe.y1, self.grid);
        for _ in 0..4_000 {
            let world = transform_bbox(x, y, orient, local).inflate(self.grid);
            if !self.collides(world) {
                self.reserve(world);
                return (x, y, world);
            }
            x = snap_to(x + self.grid * 2, self.grid);
            if x > self.max_x {
                x = self.origin_x;
                y = snap_to(y + self.grid * 2, self.grid);
            }
        }
        self.place(local, orient)
    }
}

fn point_on_ortho(px: i32, py: i32, w: WireSeg) -> bool {
    if w.x1 == w.x2 && px == w.x1 {
        py >= w.y1.min(w.y2) && py <= w.y1.max(w.y2)
    } else if w.y1 == w.y2 && py == w.y1 {
        px >= w.x1.min(w.x2) && px <= w.x1.max(w.x2)
    } else {
        false
    }
}

fn segment_hits_box(w: WireSeg, b: BBox) -> bool {
    if w.x1 == w.x2 {
        let x = w.x1;
        if x <= b.x1 || x >= b.x2 {
            return false;
        }
        let lo = w.y1.min(w.y2);
        let hi = w.y1.max(w.y2);
        hi > b.y1 && lo < b.y2
    } else if w.y1 == w.y2 {
        let y = w.y1;
        if y <= b.y1 || y >= b.y2 {
            return false;
        }
        let lo = w.x1.min(w.x2);
        let hi = w.x1.max(w.x2);
        hi > b.x1 && lo < b.x2
    } else {
        true
    }
}

fn route_clear(wires: &[WireSeg], obstacles: &[BBox], ignore: &[BBox]) -> bool {
    for w in wires {
        for obs in obstacles {
            if ignore
                .iter()
                .any(|ig| ig.x1 == obs.x1 && ig.y1 == obs.y1 && ig.x2 == obs.x2 && ig.y2 == obs.y2)
            {
                continue;
            }
            if segment_hits_box(*w, *obs) {
                return false;
            }
        }
    }
    true
}

fn l_route(a: Pt, b: Pt, corner_first_h: bool) -> Vec<WireSeg> {
    if a.x == b.x || a.y == b.y {
        WireSeg::ortho(a, b).into_iter().collect()
    } else if corner_first_h {
        let c = Pt::new(b.x, a.y);
        let mut out = Vec::new();
        if let Some(w) = WireSeg::ortho(a, c) {
            out.push(w);
        }
        if let Some(w) = WireSeg::ortho(c, b) {
            out.push(w);
        }
        out
    } else {
        let c = Pt::new(a.x, b.y);
        let mut out = Vec::new();
        if let Some(w) = WireSeg::ortho(a, c) {
            out.push(w);
        }
        if let Some(w) = WireSeg::ortho(c, b) {
            out.push(w);
        }
        out
    }
}

fn detour_route(a: Pt, b: Pt, channel: i32, horizontal_channel: bool) -> Vec<WireSeg> {
    let mut out = Vec::new();
    if horizontal_channel {
        let p1 = Pt::new(a.x, channel);
        let p2 = Pt::new(b.x, channel);
        out.extend(WireSeg::ortho(a, p1));
        out.extend(WireSeg::ortho(p1, p2));
        out.extend(WireSeg::ortho(p2, b));
    } else {
        let p1 = Pt::new(channel, a.y);
        let p2 = Pt::new(channel, b.y);
        out.extend(WireSeg::ortho(a, p1));
        out.extend(WireSeg::ortho(p1, p2));
        out.extend(WireSeg::ortho(p2, b));
    }
    out
}

/// A perpendicular crossing through the interior of both segments is not a junction.
/// An endpoint on another net (including a collinear overlap) is always unsafe.
fn touches(a: WireSeg, b: WireSeg) -> bool {
    point_on_ortho(a.x1, a.y1, b)
        || point_on_ortho(a.x2, a.y2, b)
        || point_on_ortho(b.x1, b.y1, a)
        || point_on_ortho(b.x2, b.y2, a)
}

pub fn connect_pins(
    a: Pt,
    b: Pt,
    net: &str,
    grid: i32,
    pins: &[(Pt, String)],
    obstacles: &[BBox],
    routed: &[(WireSeg, String)],
) -> Option<Vec<WireSeg>> {
    if a == b {
        return Some(Vec::new());
    }
    let foreign: Vec<_> = pins.iter().filter(|(_, n)| n != net).map(|(p, _)| *p).collect();
    let blocked: Vec<_> = routed.iter().filter(|(_, n)| n != net).map(|(w, _)| *w).collect();
    let clear = |path: &[WireSeg]| {
        path.iter().all(|w| {
            !foreign.iter().any(|p| point_on_ortho(p.x, p.y, *w))
                && !blocked.iter().any(|other| touches(*w, *other))
        })
    };
    let inside = |b: &BBox, p: Pt| p.x >= b.x1 && p.x <= b.x2 && p.y >= b.y1 && p.y <= b.y2;
    let ignore: Vec<_> = obstacles
        .iter()
        .filter(|bb| inside(bb, a) || inside(bb, b))
        .copied()
        .collect();
    let mut fallback = None;
    let mut try_path = |path: Vec<WireSeg>| {
        if !clear(&path) {
            return None;
        }
        if route_clear(&path, obstacles, &ignore) {
            return Some(path);
        }
        if fallback.is_none() {
            fallback = Some(path);
        }
        None
    };
    for horizontal in [true, false] {
        if let Some(path) = try_path(l_route(a, b, horizontal)) {
            return Some(path);
        }
    }
    for k in 1..=16 {
        for offset in [k * grid, -k * grid] {
            for p in [a, b] {
                for (channel, h) in [(p.y + offset, true), (p.x + offset, false)] {
                    if let Some(path) = try_path(detour_route(a, b, channel, h)) {
                        return Some(path);
                    }
                }
            }
        }
    }
    // Leave both pins on independent tracks when a neighbour blocks each direct exit.
    for i in [1, -1, 2, -2, 3, -3, 5, -5, 8, -8] {
        for j in [1, -1, 2, -2, 3, -3, 5, -5, 8, -8] {
            for (src, dst) in [(a, b), (b, a)] {
                let via = Pt::new(src.x + i * grid, dst.y + j * grid);
                let mut path = l_route(src, via, true);
                path.extend(l_route(via, dst, true));
                if let Some(path) = try_path(path) {
                    return Some(path);
                }
            }
        }
    }
    fallback
}

pub fn stub_away(pin: Pt, grid: i32, dir: (i32, i32)) -> Pt {
    Pt::new(pin.x + dir.0 * grid * 2, pin.y + dir.1 * grid * 2)
}
