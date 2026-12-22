//! Receiving and sending the files of documents, for the API and the pages alike.

use std::collections::HashMap;

use axum::{
    extract::{
        DefaultBodyLimit,
        multipart::{Multipart, MultipartError, MultipartRejection},
    },
    http::{
        HeaderValue, StatusCode,
        header::{
            CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
        },
    },
    response::{IntoResponse, Response},
};

use crate::{
    app::{
        Error,
        documents::{DocumentFile, MAX_DOCUMENT_BYTES},
    },
    db::document::MediaType,
};

/// The name of the form field that holds the file.
const FIELD: &str = "file";

/// A file as a person sent it.
pub struct Upload {
    pub name: String,
    pub contents: Vec<u8>,
}

/// Lets a request carry the largest document, with room for the rest of its
/// form. Axum refuses longer requests.
pub fn body_limit() -> DefaultBodyLimit {
    DefaultBodyLimit::max(MAX_DOCUMENT_BYTES + 64 * 1024)
}

/// Reads the file out of a form sent as `multipart/form-data`.
pub async fn upload(form: Result<Multipart, MultipartRejection>) -> Result<Upload, Error> {
    Ok(upload_with_fields(form).await?.0)
}

/// Reads the file out of a form, and the form's other fields by name.
pub async fn upload_with_fields(
    form: Result<Multipart, MultipartRejection>,
) -> Result<(Upload, HashMap<String, String>), Error> {
    let Ok(mut form) = form else {
        return Err(Error::Invalid(format!(
            "Send the file in a multipart/form-data form, in a field called \"{FIELD}\"."
        )));
    };
    let mut upload = None;
    let mut fields = HashMap::new();
    while let Some(mut field) = form.next_field().await.map_err(unreadable)? {
        let Some(field_name) = field.name().map(str::to_owned) else {
            continue;
        };
        if field_name != FIELD {
            fields.insert(field_name, field.text().await.map_err(unreadable)?);
            continue;
        }
        let name = field.file_name().unwrap_or_default().to_owned();
        let mut contents = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(unreadable)? {
            if contents.len() + chunk.len() > MAX_DOCUMENT_BYTES {
                return Err(Error::DocumentTooLarge);
            }
            contents.extend_from_slice(&chunk);
        }
        upload = Some(Upload { name, contents });
    }
    match upload {
        Some(upload) => Ok((upload, fields)),
        None => Err(Error::Invalid("Choose a file to attach.".to_owned())),
    }
}

/// The membership chosen in a form, if one was.
pub fn membership_field(fields: &HashMap<String, String>) -> Result<Option<i32>, Error> {
    match fields.get("membership_id").map(|id| id.trim()) {
        None | Some("") => Ok(None),
        Some(id) => id
            .parse()
            .map(Some)
            .map_err(|_| Error::Invalid("Choose one of the household's memberships.".to_owned())),
    }
}

fn unreadable(error: MultipartError) -> Error {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        Error::DocumentTooLarge
    } else {
        Error::Invalid("The file did not arrive whole. Try again.".to_owned())
    }
}

/// How a browser should treat the file of a document.
#[derive(Copy, Clone)]
pub enum Disposition {
    /// Show it in the browser.
    View,
    /// Save it under the name it was attached with.
    Download,
}

/// Sends the file of a document exactly as it was attached.
///
/// The file came from a person, so the browser is told what it is and not to
/// guess otherwise. Corg only keeps PDFs, JPEGs and PNGs, and none of those
/// can run scripts in Corg's pages when shown as what they are. An image is
/// also sandboxed. A PDF is not, because browsers then refuse to show it.
///
/// A saved page is sent as plain text, so a browser shows what it says and
/// never runs it or lays it out as a page. It is sandboxed too.
pub fn file(file: DocumentFile, disposition: Disposition) -> Response {
    let DocumentFile { document, contents } = file;
    let disposition = content_disposition(disposition, &document.name);
    let content_type = match document.media_type {
        MediaType::Html => "text/plain; charset=utf-8",
        media_type => media_type.as_str(),
    };
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(content_type)),
        (CONTENT_DISPOSITION, disposition),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ];
    let mut response = (headers, contents).into_response();
    if document.media_type != MediaType::Pdf {
        response.headers_mut().insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox"),
        );
    }
    response
}

/// Names the file for the browser. A name beyond plain ASCII is given twice:
/// once approximated, and once exactly for browsers that understand it.
fn content_disposition(disposition: Disposition, name: &str) -> HeaderValue {
    let disposition = match disposition {
        Disposition::View => "inline",
        Disposition::Download => "attachment",
    };
    let plain: String = name
        .chars()
        .map(|character| match character {
            '"' | '\\' => '_',
            ' '..='~' => character,
            _ => '_',
        })
        .collect();
    let mut value = format!("{disposition}; filename=\"{plain}\"");
    if plain != name {
        value.push_str("; filename*=UTF-8''");
        for byte in name.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    value.push(byte as char);
                }
                _ => value.push_str(&format!("%{byte:02X}")),
            }
        }
    }
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}
