//! Sending a backup and receiving one to restore, for the API and the pages alike.

use std::fs::File;

use axum::{
    body::{Body, Bytes},
    extract::{
        DefaultBodyLimit,
        multipart::{Multipart, MultipartRejection},
    },
    http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use futures_util::stream;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::app::{Corg, Error, backups::Backup};

/// The name of the form field that holds the backup.
const FIELD: &str = "file";

/// A backup holds every document, so it is far larger than other requests.
/// Axum's own limit is off for it: [`upload`] counts what arrives and
/// stops at the most this installation restores.
pub fn body_limit() -> DefaultBodyLimit {
    DefaultBodyLimit::disable()
}

/// Sends a backup as a file to save, piece by piece.
pub fn file(backup: Backup) -> Response {
    let name = format!("corg-backup-{}.zip", backup.created_at.format("%Y-%m-%d"));
    let headers = [
        (CONTENT_TYPE, "application/zip".to_owned()),
        (CONTENT_LENGTH, backup.size_bytes.to_string()),
        (
            CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        ),
    ];
    let file = tokio::fs::File::from_std(backup.file);
    let pieces = stream::try_unfold(file, |mut file| async move {
        let mut piece = vec![0; 64 * 1024];
        let read = file.read(&mut piece).await?;
        piece.truncate(read);
        Ok::<_, std::io::Error>((read > 0).then(|| (Bytes::from(piece), file)))
    });
    (headers, Body::from_stream(pieces)).into_response()
}

/// Receives the backup in a form sent as `multipart/form-data`, without
/// holding it in memory. Nothing is received unless a backup can be
/// restored here, and no more than this installation restores.
pub async fn upload(
    corg: &Corg,
    form: Result<Multipart, MultipartRejection>,
) -> Result<File, Error> {
    corg.check_restorable().await?;
    let Ok(mut form) = form else {
        return Err(Error::Invalid(format!(
            "Send the backup in a multipart/form-data form, in a field called \"{FIELD}\"."
        )));
    };
    let cut_off = |_| Error::Invalid("Corg did not receive the full backup. Try again.".to_owned());
    while let Some(mut field) = form.next_field().await.map_err(cut_off)? {
        if field.name() != Some(FIELD) {
            continue;
        }
        let mut file = tokio::fs::File::from_std(corg.backup_workfile()?);
        let mut size: u64 = 0;
        while let Some(piece) = field.chunk().await.map_err(cut_off)? {
            size += piece.len() as u64;
            corg.check_backup_size(size)?;
            file.write_all(&piece).await?;
        }
        if size == 0 {
            break;
        }
        file.rewind().await?;
        return Ok(file.into_std().await);
    }
    Err(Error::Invalid("Select a backup to restore.".to_owned()))
}
