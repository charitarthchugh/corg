//! The settings PaddleOCR publishes beside each model, in `inference.yml`.

use std::{fs, path::Path};

use serde_yaml_ng::Value;

use super::PhotoReadError;

/// How to prepare a photo for the detection model and read its answer.
#[derive(Debug)]
pub struct DetectionSettings {
    /// Whether the model was trained on blue, green, red rather than red,
    /// green, blue.
    pub blue_first: bool,
    pub scale: f32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// A pixel is text when the model scores it above this.
    pub thresh: f32,
    /// A text box is kept when its pixels average above this.
    pub box_thresh: f32,
    pub max_candidates: usize,
    /// How far to grow a text box, because the model marks only the core of
    /// each line.
    pub unclip_ratio: f32,
}

/// How to prepare a line for the recognition model and read its answer.
#[derive(Debug)]
pub struct RecognitionSettings {
    pub blue_first: bool,
    pub height: u32,
    /// Narrower lines are padded to this width.
    pub width: u32,
    /// The characters the model can answer with, in its order.
    pub characters: Vec<String>,
}

impl DetectionSettings {
    pub fn from_file(path: &Path) -> Result<Self, PhotoReadError> {
        let file = read(path)?;
        let wrong = |what: &str| wrong(path, what);
        let normalize =
            transform(&file, "NormalizeImage").ok_or_else(|| wrong("NormalizeImage"))?;
        let post = &file["PostProcess"];
        if post["name"].as_str() != Some("DBPostProcess") {
            return Err(wrong("PostProcess.name"));
        }
        let number = |name: &str| {
            post[name]
                .as_f64()
                .map(|value| value as f32)
                .ok_or_else(|| wrong(name))
        };
        Ok(Self {
            blue_first: blue_first(&file),
            scale: normalize["scale"]
                .as_str()
                .and_then(fraction)
                .or_else(|| normalize["scale"].as_f64().map(|value| value as f32))
                .ok_or_else(|| wrong("scale"))?,
            mean: three(&normalize["mean"]).ok_or_else(|| wrong("mean"))?,
            std: three(&normalize["std"]).ok_or_else(|| wrong("std"))?,
            thresh: number("thresh")?,
            box_thresh: number("box_thresh")?,
            max_candidates: number("max_candidates")? as usize,
            unclip_ratio: number("unclip_ratio")?,
        })
    }
}

impl RecognitionSettings {
    pub fn from_file(path: &Path) -> Result<Self, PhotoReadError> {
        let file = read(path)?;
        let wrong = |what: &str| wrong(path, what);
        let post = &file["PostProcess"];
        if post["name"].as_str() != Some("CTCLabelDecode") {
            return Err(wrong("PostProcess.name"));
        }
        let shape = transform(&file, "RecResizeImg")
            .and_then(|resize| resize["image_shape"].as_sequence())
            .ok_or_else(|| wrong("RecResizeImg"))?;
        let side = |index: usize| {
            shape
                .get(index)
                .and_then(Value::as_u64)
                .map(|side| side as u32)
                .ok_or_else(|| wrong("image_shape"))
        };
        let characters = post["character_dict"]
            .as_sequence()
            .ok_or_else(|| wrong("character_dict"))?
            .iter()
            .map(|character| match character {
                Value::String(character) => Ok(character.clone()),
                // An unquoted digit or the like, which YAML does not read as text.
                Value::Number(number) => Ok(number.to_string()),
                Value::Bool(flag) => Ok(flag.to_string()),
                _ => Err(wrong("character_dict")),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            blue_first: blue_first(&file),
            height: side(1)?,
            width: side(2)?,
            characters,
        })
    }
}

fn read(path: &Path) -> Result<Value, PhotoReadError> {
    let text = fs::read_to_string(path)
        .map_err(|_| PhotoReadError::ModelsNotInstalled(path.to_owned()))?;
    serde_yaml_ng::from_str(&text)
        .map_err(|error| PhotoReadError::Models(format!("{}: {error}", path.display())))
}

fn wrong(path: &Path, what: &str) -> PhotoReadError {
    PhotoReadError::Models(format!("{} has no usable {what}", path.display()))
}

/// The settings of one of the steps listed under `PreProcess.transform_ops`.
fn transform<'a>(file: &'a Value, name: &str) -> Option<&'a Value> {
    file["PreProcess"]["transform_ops"]
        .as_sequence()?
        .iter()
        .find_map(|step| step.get(name))
}

fn blue_first(file: &Value) -> bool {
    transform(file, "DecodeImage").is_none_or(|decode| decode["img_mode"].as_str() != Some("RGB"))
}

fn three(value: &Value) -> Option<[f32; 3]> {
    let numbers: Vec<f32> = value
        .as_sequence()?
        .iter()
        .map(|number| number.as_f64().map(|number| number as f32))
        .collect::<Option<_>>()?;
    numbers.try_into().ok()
}

/// PaddleOCR writes the scale as a sum to work out: `1./255.`.
fn fraction(text: &str) -> Option<f32> {
    match text.split_once('/') {
        Some((above, below)) => {
            Some(above.trim().parse::<f32>().ok()? / below.trim().parse::<f32>().ok()?)
        }
        None => text.trim().parse().ok(),
    }
}
