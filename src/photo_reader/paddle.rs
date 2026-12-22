//! The photo reader that runs PaddleOCR's models with ONNX Runtime.
//!
//! This is the only place that uses the `ort` crate. Corg does the steps
//! around the two models itself, following PaddleOCR's own pipeline so that
//! the models see what they were trained on.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::Mutex,
};

use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, imageops};
use ort::{session::Session, value::Tensor};

use super::{
    PhotoReadError, PhotoReader, Point, TextLine,
    settings::{DetectionSettings, RecognitionSettings},
    text_boxes::text_boxes,
};

// How PaddleOCR's pipeline sizes a photo for detection. These are its
// defaults, which the model's settings file leaves out: keep the photo's own
// size unless a side is outside these limits, then round each side to what
// the model can take.
const SHORTEST_SIDE: f32 = 64.0;
const LONGEST_SIDE: f32 = 4000.0;
const SIDE_MULTIPLE: f32 = 32.0;

/// Lines whose top left corners are within this many pixels of each other in
/// height are on the same row. PaddleOCR's value.
const SAME_ROW: f32 = 10.0;

/// The widest line the recognition model is given. PaddleOCR's limit.
const WIDEST_LINE: u32 = 3200;

/// A line at least this many times taller than wide is taken to run down the
/// photo and is turned on its side. PaddleOCR's rule.
const UPRIGHT_LINE: f32 = 1.5;

/// Reads photos with a PaddleOCR detection model and recognition model.
pub struct PaddleReader {
    // ONNX Runtime runs one photo at a time on each model.
    detection: Mutex<Session>,
    recognition: Mutex<Session>,
    detection_settings: DetectionSettings,
    recognition_settings: RecognitionSettings,
}

impl PaddleReader {
    /// Loads the models from a folder holding `detection/inference.onnx`,
    /// `detection/inference.yml` and the same two files under
    /// `recognition`, as PaddleOCR publishes them.
    pub fn from_folder(models: &Path) -> Result<Self, PhotoReadError> {
        let file = |model: &str, name: &str| -> Result<PathBuf, PhotoReadError> {
            let path = models.join(model).join(name);
            if path.is_file() {
                Ok(path)
            } else {
                Err(PhotoReadError::ModelsNotInstalled(path))
            }
        };
        let environment = ort::init().build().map_err(model_error)?;
        let session = |path: PathBuf| {
            Session::builder(&environment)
                .and_then(|mut builder| builder.commit_from_file(&path))
                .map(Mutex::new)
                .map_err(|error| PhotoReadError::Models(format!("{}: {error}", path.display())))
        };
        let detection_settings =
            DetectionSettings::from_file(&file("detection", "inference.yml")?)?;
        let recognition_settings =
            RecognitionSettings::from_file(&file("recognition", "inference.yml")?)?;
        Ok(Self {
            detection: session(file("detection", "inference.onnx")?)?,
            recognition: session(file("recognition", "inference.onnx")?)?,
            detection_settings,
            recognition_settings,
        })
    }

    /// Where the lines of text are on the photo, from the top down.
    fn find_lines(&self, photo: &RgbImage) -> Result<Vec<[Point; 4]>, PhotoReadError> {
        let settings = &self.detection_settings;
        let (width, height) = detection_size(photo.width(), photo.height());
        let resized = imageops::resize(photo, width, height, imageops::FilterType::Triangle);
        // The settings scale a pixel's 0 to 255 value.
        let input = tensor(&resized, settings.blue_first, |value, channel, _| {
            (value * settings.scale - settings.mean[channel]) / settings.std[channel]
        })?;

        let mut model = self.detection.lock().unwrap();
        let outputs = model.run(ort::inputs![input]).map_err(model_error)?;
        let (shape, scores) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(model_error)?;
        let [.., rows, columns] = shape[..] else {
            return Err(PhotoReadError::Models(format!(
                "the detection model answered with shape {shape:?}"
            )));
        };
        let (rows, columns) = (rows as usize, columns as usize);

        let (across, down) = (
            photo.width() as f32 / columns as f32,
            photo.height() as f32 / rows as f32,
        );
        let mut boxes: Vec<[Point; 4]> = text_boxes(scores, columns, rows, settings)
            .into_iter()
            .map(|corners| {
                corners.map(|corner| Point {
                    x: (corner.x * across).round().clamp(0.0, photo.width() as f32),
                    y: (corner.y * down).round().clamp(0.0, photo.height() as f32),
                })
            })
            .collect();
        boxes.sort_by(|a, b| a[0].y.total_cmp(&b[0].y).then(a[0].x.total_cmp(&b[0].x)));
        // Lines printed side by side rarely start at exactly the same
        // height, so those that nearly do are put left to right, as
        // PaddleOCR does.
        for sorted in 1..boxes.len() {
            let mut index = sorted;
            while index > 0
                && (boxes[index][0].y - boxes[index - 1][0].y).abs() < SAME_ROW
                && boxes[index][0].x < boxes[index - 1][0].x
            {
                boxes.swap(index, index - 1);
                index -= 1;
            }
        }
        Ok(boxes)
    }

    /// The text of one line and how sure the model is of it.
    fn read_line(&self, line: &RgbImage) -> Result<(String, f32), PhotoReadError> {
        let settings = &self.recognition_settings;
        let ratio = line.width() as f32 / line.height() as f32;
        let width = ((settings.height as f32 * ratio).ceil() as u32).clamp(1, WIDEST_LINE);
        let resized =
            imageops::resize(line, width, settings.height, imageops::FilterType::Triangle);
        // A narrow line is padded on the right with the mid grey that the
        // model sees as nothing.
        let mut padded = RgbImage::from_pixel(
            width.max(settings.width),
            settings.height,
            Rgb([127, 127, 127]),
        );
        imageops::replace(&mut padded, &resized, 0, 0);
        let filled = width;
        let input = tensor(&padded, settings.blue_first, |value, _, x| {
            if x < filled {
                (value / 255.0 - 0.5) / 0.5
            } else {
                0.0
            }
        })?;

        let mut model = self.recognition.lock().unwrap();
        let outputs = model.run(ort::inputs![input]).map_err(model_error)?;
        let (shape, scores) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(model_error)?;
        let [_, _, choices] = shape[..] else {
            return Err(PhotoReadError::Models(format!(
                "the recognition model answered with shape {shape:?}"
            )));
        };
        // The model's choices are "nothing", then the published characters,
        // then a space.
        if choices as usize != settings.characters.len() + 2 {
            return Err(PhotoReadError::Models(format!(
                "the recognition model chooses between {choices} characters but its settings list {}",
                settings.characters.len()
            )));
        }
        Ok(decode(scores, choices as usize, &settings.characters))
    }
}

impl PhotoReader for PaddleReader {
    fn read(&self, photo: &[u8]) -> Result<Vec<TextLine>, PhotoReadError> {
        let photo = upright(photo)?;
        let mut lines = Vec::new();
        for corners in self.find_lines(&photo)? {
            let (text, confidence) = self.read_line(&straightened(&photo, &corners))?;
            let text = text.trim();
            if !text.is_empty() {
                lines.push(TextLine {
                    text: text.to_owned(),
                    corners,
                    confidence,
                });
            }
        }
        Ok(lines)
    }
}

fn model_error(error: ort::Error) -> PhotoReadError {
    PhotoReadError::Models(error.to_string())
}

/// Decodes a JPEG or PNG and turns it the way its EXIF data says it should
/// be seen. A phone held sideways saves the photo sideways and records the
/// turn there.
fn upright(photo: &[u8]) -> Result<RgbImage, PhotoReadError> {
    let not_a_photo = |error: image::ImageError| PhotoReadError::NotAPhoto(error.to_string());
    let mut decoder = ImageReader::new(Cursor::new(photo))
        .with_guessed_format()
        .map_err(|error| PhotoReadError::NotAPhoto(error.to_string()))?
        .into_decoder()
        .map_err(not_a_photo)?;
    let orientation = decoder.orientation().map_err(not_a_photo)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(not_a_photo)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgb8())
}

/// The size a photo is given to the detection model at.
fn detection_size(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width as f32, height as f32);
    let mut scale = 1.0;
    if width.min(height) < SHORTEST_SIDE {
        scale = SHORTEST_SIDE / width.min(height);
    }
    if width.max(height) * scale > LONGEST_SIDE {
        scale = LONGEST_SIDE / width.max(height);
    }
    let side = |side: f32| {
        ((side * scale / SIDE_MULTIPLE).round() * SIDE_MULTIPLE).max(SIDE_MULTIPLE) as u32
    };
    (side(width), side(height))
}

/// The image as the models take it: one photo, three colours, each a grid of
/// numbers worked out from a pixel's 0 to 255 value, its colour's place and
/// its column.
fn tensor(
    image: &RgbImage,
    blue_first: bool,
    number: impl Fn(f32, usize, u32) -> f32,
) -> Result<Tensor<f32>, PhotoReadError> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut numbers = vec![0.0; 3 * width * height];
    for (x, y, pixel) in image.enumerate_pixels() {
        for channel in 0..3 {
            let colour = if blue_first { 2 - channel } else { channel };
            numbers[channel * width * height + y as usize * width + x as usize] =
                number(pixel[colour] as f32, channel, x);
        }
    }
    Tensor::from_array(([1, 3, height, width], numbers)).map_err(model_error)
}

/// Cuts one line out of the photo and lays it level.
fn straightened(photo: &RgbImage, corners: &[Point; 4]) -> RgbImage {
    let [top_left, top_right, bottom_right, bottom_left] = *corners;
    let distance = |a: Point, b: Point| (a.x - b.x).hypot(a.y - b.y);
    let width = distance(top_left, top_right)
        .max(distance(bottom_left, bottom_right))
        .max(1.0) as u32;
    let height = distance(top_left, bottom_left)
        .max(distance(top_right, bottom_right))
        .max(1.0) as u32;
    let line = RgbImage::from_fn(width, height, |x, y| {
        let (across, down) = (x as f32 / width as f32, y as f32 / height as f32);
        let top = (
            top_left.x + (top_right.x - top_left.x) * across,
            top_left.y + (top_right.y - top_left.y) * across,
        );
        let bottom = (
            bottom_left.x + (bottom_right.x - bottom_left.x) * across,
            bottom_left.y + (bottom_right.y - bottom_left.y) * across,
        );
        colour_at(
            photo,
            top.0 + (bottom.0 - top.0) * down,
            top.1 + (bottom.1 - top.1) * down,
        )
    });
    if height as f32 / width as f32 >= UPRIGHT_LINE {
        imageops::rotate270(&line)
    } else {
        line
    }
}

/// The colour at a point between pixels, blended from the four around it.
/// Points off the photo take the colour of its edge.
fn colour_at(photo: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let x = x.clamp(0.0, (photo.width() - 1) as f32);
    let y = y.clamp(0.0, (photo.height() - 1) as f32);
    let (left, top) = (x.floor() as u32, y.floor() as u32);
    let (right, bottom) = (
        (left + 1).min(photo.width() - 1),
        (top + 1).min(photo.height() - 1),
    );
    let (across, down) = (x - left as f32, y - top as f32);
    let mut colour = [0; 3];
    for (channel, value) in colour.iter_mut().enumerate() {
        let at = |x: u32, y: u32| photo.get_pixel(x, y)[channel] as f32;
        let above = at(left, top) * (1.0 - across) + at(right, top) * across;
        let below = at(left, bottom) * (1.0 - across) + at(right, bottom) * across;
        *value = (above * (1.0 - down) + below * down).round() as u8;
    }
    Rgb(colour)
}

/// Turns the recognition model's answer into text. For each step along the
/// line the model scores every choice. The best choice of each step is kept,
/// then repeats of the same choice and "nothing" are dropped. The confidence
/// is the average score of the characters kept.
fn decode(scores: &[f32], choices: usize, characters: &[String]) -> (String, f32) {
    let mut text = String::new();
    let (mut sum, mut kept) = (0.0, 0);
    let mut previous = 0;
    for step in scores.chunks_exact(choices) {
        let (best, score) = step
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        if best != 0 && best != previous {
            match characters.get(best - 1) {
                Some(character) => text.push_str(character),
                None => text.push(' '),
            }
            sum += score;
            kept += 1;
        }
        previous = best;
    }
    let confidence = if kept == 0 { 0.0 } else { sum / kept as f32 };
    (text, confidence.clamp(0.0, 1.0))
}
