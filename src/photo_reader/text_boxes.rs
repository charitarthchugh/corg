//! Turns the detection model's answer into text boxes.
//!
//! The model scores every pixel for how likely it is to be inside a line of
//! text. Each patch of likely pixels becomes the smallest rectangle around
//! it, at any angle, which is then grown because the model marks only the
//! core of a line. This is PaddleOCR's `DBPostProcess`, which does the same
//! with OpenCV.

use super::{Point, settings::DetectionSettings};

/// Boxes with a side shorter than this many pixels of the model's answer are
/// noise. PaddleOCR's fixed value.
const SMALLEST_SIDE: f32 = 3.0;

/// A rectangle at any angle.
#[derive(Clone, Copy, Debug)]
struct Rectangle {
    centre: (f32, f32),
    /// A unit vector along one pair of sides. The other pair is at a right
    /// angle to it.
    along: (f32, f32),
    half_length: f32,
    half_breadth: f32,
}

impl Rectangle {
    fn across(&self) -> (f32, f32) {
        (-self.along.1, self.along.0)
    }

    fn shortest_side(&self) -> f32 {
        2.0 * self.half_length.min(self.half_breadth)
    }

    fn grown_by(self, distance: f32) -> Self {
        Self {
            half_length: self.half_length + distance,
            half_breadth: self.half_breadth + distance,
            ..self
        }
    }

    fn contains(&self, x: f32, y: f32, slack: f32) -> bool {
        let (dx, dy) = (x - self.centre.0, y - self.centre.1);
        let across = self.across();
        (dx * self.along.0 + dy * self.along.1).abs() <= self.half_length + slack
            && (dx * across.0 + dy * across.1).abs() <= self.half_breadth + slack
    }

    /// Top left, top right, bottom right, bottom left, chosen as PaddleOCR
    /// does: the two leftmost corners are the left side.
    fn corners(&self) -> [Point; 4] {
        let across = self.across();
        let corner = |length: f32, breadth: f32| Point {
            x: self.centre.0
                + self.along.0 * self.half_length * length
                + across.0 * self.half_breadth * breadth,
            y: self.centre.1
                + self.along.1 * self.half_length * length
                + across.1 * self.half_breadth * breadth,
        };
        let mut corners = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        corners.sort_by(|a, b| a.x.total_cmp(&b.x));
        let [
            mut top_left,
            mut bottom_left,
            mut top_right,
            mut bottom_right,
        ] = corners;
        if top_left.y > bottom_left.y {
            std::mem::swap(&mut top_left, &mut bottom_left);
        }
        if top_right.y > bottom_right.y {
            std::mem::swap(&mut top_right, &mut bottom_right);
        }
        [top_left, top_right, bottom_right, bottom_left]
    }
}

/// The text boxes in the model's answer, which scores `width` by `height`
/// pixels row by row. Corners are in the answer's own pixels.
pub fn text_boxes(
    scores: &[f32],
    width: usize,
    height: usize,
    settings: &DetectionSettings,
) -> Vec<[Point; 4]> {
    assert_eq!(scores.len(), width * height);
    let mut seen = vec![false; scores.len()];
    let mut boxes = Vec::new();
    let mut patches = 0;
    for start in 0..scores.len() {
        if seen[start] || scores[start] <= settings.thresh {
            continue;
        }
        let patch = patch_from(start, scores, width, height, settings.thresh, &mut seen);
        patches += 1;
        if patches > settings.max_candidates {
            break;
        }
        let Some(rectangle) = smallest_rectangle(&hull(patch)) else {
            continue;
        };
        if rectangle.shortest_side() < SMALLEST_SIDE
            || average_score(&rectangle, scores, width, height) < settings.box_thresh
        {
            continue;
        }
        // PaddleOCR grows the box by its area times the ratio over its
        // perimeter, with rounded corners, and takes the smallest rectangle
        // around that: the same rectangle with every side moved out.
        let (length, breadth) = (2.0 * rectangle.half_length, 2.0 * rectangle.half_breadth);
        let distance = length * breadth * settings.unclip_ratio / (2.0 * (length + breadth));
        let grown = rectangle.grown_by(distance);
        if grown.shortest_side() < SMALLEST_SIDE + 2.0 {
            continue;
        }
        boxes.push(grown.corners());
    }
    boxes
}

/// The pixels above the threshold that touch the starting one, directly or
/// through others, sideways, up, down or diagonally.
fn patch_from(
    start: usize,
    scores: &[f32],
    width: usize,
    height: usize,
    thresh: f32,
    seen: &mut [bool],
) -> Vec<(i32, i32)> {
    let mut patch = Vec::new();
    let mut waiting = vec![start];
    seen[start] = true;
    while let Some(index) = waiting.pop() {
        let (x, y) = ((index % width) as i32, (index / width) as i32);
        patch.push((x, y));
        for (dx, dy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            let neighbour = ny as usize * width + nx as usize;
            if !seen[neighbour] && scores[neighbour] > thresh {
                seen[neighbour] = true;
                waiting.push(neighbour);
            }
        }
    }
    patch
}

/// The corners of the smallest convex shape around the points, anticlockwise.
fn hull(mut points: Vec<(i32, i32)>) -> Vec<(f32, f32)> {
    points.sort_unstable();
    points.dedup();
    if points.len() < 3 {
        return Vec::new();
    }
    let turn = |o: (i32, i32), a: (i32, i32), b: (i32, i32)| {
        (a.0 - o.0) as i64 * (b.1 - o.1) as i64 - (a.1 - o.1) as i64 * (b.0 - o.0) as i64
    };
    let mut hull: Vec<(i32, i32)> = Vec::new();
    for half in 0..2 {
        let start = hull.len();
        let ordered: Box<dyn Iterator<Item = &(i32, i32)>> = if half == 0 {
            Box::new(points.iter())
        } else {
            Box::new(points.iter().rev())
        };
        for &point in ordered {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0
            {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
    }
    hull.into_iter()
        .map(|(x, y)| (x as f32, y as f32))
        .collect()
}

/// The rectangle of least area around a convex shape. One of its sides
/// always lies along a side of the shape, so each is tried.
fn smallest_rectangle(hull: &[(f32, f32)]) -> Option<Rectangle> {
    let mut smallest: Option<(f32, Rectangle)> = None;
    for (index, &from) in hull.iter().enumerate() {
        let to = hull[(index + 1) % hull.len()];
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        if length == 0.0 {
            continue;
        }
        let along = ((to.0 - from.0) / length, (to.1 - from.1) / length);
        let across = (-along.1, along.0);
        let (mut low, mut high) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for point in hull {
            let a = point.0 * along.0 + point.1 * along.1;
            let b = point.0 * across.0 + point.1 * across.1;
            low = (low.0.min(a), low.1.min(b));
            high = (high.0.max(a), high.1.max(b));
        }
        let area = (high.0 - low.0) * (high.1 - low.1);
        if smallest.is_none_or(|(least, _)| area < least) {
            let (a, b) = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
            smallest = Some((
                area,
                Rectangle {
                    centre: (a * along.0 + b * across.0, a * along.1 + b * across.1),
                    along,
                    half_length: (high.0 - low.0) / 2.0,
                    half_breadth: (high.1 - low.1) / 2.0,
                },
            ));
        }
    }
    smallest.map(|(_, rectangle)| rectangle)
}

/// The average score of the pixels in the rectangle, counting those its
/// edge passes through.
fn average_score(rectangle: &Rectangle, scores: &[f32], width: usize, height: usize) -> f32 {
    let corners = rectangle.corners();
    let limit = |value: f32, most: usize| (value.max(0.0) as usize).min(most - 1);
    let left = limit(
        corners.iter().map(|c| c.x).fold(f32::MAX, f32::min).floor(),
        width,
    );
    let right = limit(
        corners.iter().map(|c| c.x).fold(f32::MIN, f32::max).ceil(),
        width,
    );
    let top = limit(
        corners.iter().map(|c| c.y).fold(f32::MAX, f32::min).floor(),
        height,
    );
    let bottom = limit(
        corners.iter().map(|c| c.y).fold(f32::MIN, f32::max).ceil(),
        height,
    );
    let (mut sum, mut count) = (0.0, 0);
    for y in top..=bottom {
        for x in left..=right {
            if rectangle.contains(x as f32, y as f32, 0.5) {
                sum += scores[y * width + x];
                count += 1;
            }
        }
    }
    if count == 0 { 0.0 } else { sum / count as f32 }
}
