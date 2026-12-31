//! # gecko-core
//!
//! The consolidation engine behind Gecko Backup Consolidator. It is UI-agnostic: the
//! desktop app and the `gecko` command-line tool both drive it through [`engine::Engine`].
//!
//! Safety guarantees:
//! - Sources are only ever opened for reading. The exceptions, both opt-out and never
//!   replacing existing files, are the source marker file and a per-run duplicate report
//!   (`Gecko-Duplicates-<session>.csv`) at the source root.
//! - Nothing on the master is ever overwritten or deleted; new files are written to a
//!   temporary name and moved into place atomically.
//! - Every stored file is content-hashed (BLAKE3) for deduplication and verification.

pub mod catalog;
pub mod categories;
pub mod connection;
pub mod copy;
pub mod crypto;
pub mod drives;
pub mod engine;
pub mod exif;
pub mod master;
pub mod plan;
pub mod report;
pub mod scan;
pub mod sensitive;
pub mod session;
pub mod settings;
pub mod util;
pub mod zipper;

#[cfg(test)]
pub(crate) mod testutil;
