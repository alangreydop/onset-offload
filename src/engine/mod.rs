//! Copy engine: read the card once, hash while reading, write every
//! destination in parallel, and leave enough on disk to resume.

pub mod copy;
pub mod hash;
