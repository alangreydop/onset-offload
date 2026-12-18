//! One reader, one thread per destination.
//!
//! The source is read once. Each block goes to every destination through a
//! short queue, so memory stays bounded and the slowest disk sets the pace. A
//! destination that fails stops receiving data without affecting the others.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::thread;

use super::hash::{ExtraAlgos, HashCheckpoint, MultiHasher};

/// Suffix of a file that is still being written.
pub const PART_SUFFIX: &str = ".onsetpart";

const BLOCK_SIZE: usize = 4 * 1024 * 1024;
/// Blocks waiting per destination before the reader has to wait.
const QUEUE_BLOCKS: usize = 4;
const CHECKPOINT_EVERY: u64 = 32 * 1024 * 1024;

pub trait DestinationWriter: Send {
    fn write_chunk(&mut self, data: &[u8]) -> io::Result<()>;
    /// Flush to disk and, unless publishing is deferred, take the final name.
    fn finalize(&mut self) -> io::Result<()>;
}

/// `clip.mov` -> `clip.mov.onsetpart`
pub fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().map(OsString::from).unwrap_or_default();
    name.push(PART_SUFFIX);
    dest.with_file_name(name)
}

/// Writes to a partial file and renames it once it is complete.
pub struct LocalWriter {
    file: File,
    part: PathBuf,
    dest: PathBuf,
    publish: bool,
    /// Delete the partial if the copy does not finish. Never for resumed
    /// partials: they are the operator's evidence.
    discard_on_drop: bool,
}

impl LocalWriter {
    pub fn create(dest: &Path) -> io::Result<Self> {
        Self::start(dest, true)
    }

    /// Like [`Self::create`], but `finalize` leaves the partial's name in place
    /// so the caller can verify it before publishing.
    pub fn create_deferred(dest: &Path) -> io::Result<Self> {
        Self::start(dest, false)
    }

    fn start(dest: &Path, publish: bool) -> io::Result<Self> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let part = part_path(dest);
        // `create_new` never follows a symlink planted at the partial's name
        // and never overwrites a partial somebody may still need.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        Ok(Self {
            file,
            part,
            dest: dest.to_path_buf(),
            publish,
            discard_on_drop: true,
        })
    }

    /// Continue an existing partial from `offset`, dropping anything after it.
    pub fn create_resuming(dest: &Path, offset: u64) -> io::Result<Self> {
        Self::reopen(dest, offset, true)
    }

    /// Like [`Self::create_resuming`], but `finalize` leaves the partial's name
    /// in place so the caller can verify it before publishing.
    pub fn create_resuming_deferred(dest: &Path, offset: u64) -> io::Result<Self> {
        Self::reopen(dest, offset, false)
    }

    fn reopen(dest: &Path, offset: u64, publish: bool) -> io::Result<Self> {
        let part = part_path(dest);
        if !fs::symlink_metadata(&part)?.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("partial is not a regular file: {}", part.display()),
            ));
        }
        let mut options = OpenOptions::new();
        options.write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&part)?;
        let len = file.metadata()?.len();
        if len < offset {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("partial has {len} bytes, expected at least {offset}"),
            ));
        }
        file.set_len(offset)?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            file,
            part,
            dest: dest.to_path_buf(),
            publish,
            discard_on_drop: false,
        })
    }
}

impl DestinationWriter for LocalWriter {
    fn write_chunk(&mut self, data: &[u8]) -> io::Result<()> {
        self.file.write_all(data)
    }

    fn finalize(&mut self) -> io::Result<()> {
        self.file.sync_all()?;
        if self.publish {
            fs::rename(&self.part, &self.dest)?;
        }
        self.discard_on_drop = false;
        Ok(())
    }
}

impl Drop for LocalWriter {
    fn drop(&mut self) {
        if self.discard_on_drop {
            let _ = fs::remove_file(&self.part);
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResumeFrom {
    pub offset: u64,
    pub checkpoint: HashCheckpoint,
}

#[derive(Debug)]
pub struct DestinationReport {
    pub result: Result<(), String>,
}

#[derive(Debug)]
pub struct CopyOutcome {
    /// After a resume this only covers the bytes read in this run.
    pub source_xxh64: u64,
    pub source_md5: Option<String>,
    pub source_sha1: Option<String>,
    /// Same order as the writers passed in.
    pub destinations: Vec<DestinationReport>,
}

type Queue = Option<SyncSender<Message>>;

/// Called with the offset and the hash state that covers everything before it.
pub type OnCheckpoint<'a> = &'a dyn Fn(u64, &HashCheckpoint);

enum Message {
    Block(Arc<Vec<u8>>),
    /// Answer once everything before this has been written.
    Barrier(Sender<()>),
    Finish,
}

/// Copy `source` to every writer.
///
/// `on_progress` gets the absolute position in the source. `on_checkpoint` is
/// called only when every destination has written up to that offset, so a
/// checkpoint never promises more than the partials hold. The source is read
/// to the end even with no writers left, because its digest is still needed.
///
/// Returns `Err` only for source errors; destination errors are in the report.
pub fn copy_fan_out_multi_resumable(
    source: &Path,
    writers: Vec<Box<dyn DestinationWriter>>,
    algos: ExtraAlgos,
    resume: Option<ResumeFrom>,
    on_progress: Option<&(dyn Fn(u64) + Sync)>,
    on_checkpoint: Option<OnCheckpoint>,
) -> io::Result<CopyOutcome> {
    let mut reader = File::open(source)?;
    let mut position = 0;
    let mut hasher = match resume {
        None => MultiHasher::new(algos),
        Some(from) => {
            reader.seek(SeekFrom::Start(from.offset))?;
            position = from.offset;
            MultiHasher::resume(algos, &from.checkpoint).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "unusable hash checkpoint")
            })?
        }
    };

    thread::scope(|scope| {
        let mut queues: Vec<Queue> = Vec::new();
        let mut workers = Vec::new();
        for writer in writers {
            let (queue, inbox) = sync_channel(QUEUE_BLOCKS);
            queues.push(Some(queue));
            workers.push(scope.spawn(move || drain(writer, inbox)));
        }

        let mut last_checkpoint = position;
        loop {
            // On error the queues drop without `Finish`, so nothing is published.
            let block = read_block(&mut reader)?;
            if block.is_empty() {
                break;
            }
            position += block.len() as u64;
            let block = Arc::new(block);
            for queue in &mut queues {
                send_or_retire(queue, Message::Block(Arc::clone(&block)));
            }
            // Let both writers start while the reader computes the checksums.
            hasher.update(&block);
            if let Some(report) = on_progress {
                report(position);
            }
            if let Some(save) = on_checkpoint {
                if position - last_checkpoint >= CHECKPOINT_EVERY {
                    last_checkpoint = position;
                    if all_caught_up(&mut queues) {
                        if let Some(state) = hasher.checkpoint() {
                            save(position, &state);
                        }
                    }
                }
            }
        }
        for queue in &mut queues {
            send_or_retire(queue, Message::Finish);
        }
        drop(queues);

        let destinations = workers
            .into_iter()
            .map(|worker| DestinationReport {
                result: match worker.join() {
                    Ok(result) => result.map_err(|err| err.to_string()),
                    Err(_) => Err("destination writer panicked".to_string()),
                },
            })
            .collect();
        let digest = hasher.finish();
        Ok(CopyOutcome {
            source_xxh64: digest.xxh64,
            source_md5: digest.md5,
            source_sha1: digest.sha1,
            destinations,
        })
    })
}

fn read_block(reader: &mut File) -> io::Result<Vec<u8>> {
    let mut block = Vec::with_capacity(BLOCK_SIZE);
    reader.take(BLOCK_SIZE as u64).read_to_end(&mut block)?;
    Ok(block)
}

/// A worker that hit an error has hung up; stop feeding it. Its error comes
/// back when the thread is joined.
fn send_or_retire(queue: &mut Queue, message: Message) {
    if queue.as_ref().is_some_and(|q| q.send(message).is_err()) {
        *queue = None;
    }
}

fn all_caught_up(queues: &mut [Queue]) -> bool {
    let (done, answers) = channel();
    for queue in queues.iter_mut() {
        send_or_retire(queue, Message::Barrier(done.clone()));
    }
    drop(done);
    answers.iter().count() == queues.len()
}

fn drain(mut writer: Box<dyn DestinationWriter>, inbox: Receiver<Message>) -> io::Result<()> {
    for message in inbox {
        match message {
            Message::Block(block) => writer.write_chunk(&block)?,
            Message::Barrier(done) => {
                let _ = done.send(());
            }
            Message::Finish => return writer.finalize(),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Interrupted,
        "copy stopped before the end of the source",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const ALL: ExtraAlgos = ExtraAlgos {
        md5: true,
        sha1: true,
    };

    struct FailsAfter(usize);
    impl DestinationWriter for FailsAfter {
        fn write_chunk(&mut self, _: &[u8]) -> io::Result<()> {
            if self.0 == 0 {
                return Err(io::Error::other("disk full"));
            }
            self.0 -= 1;
            Ok(())
        }
        fn finalize(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_full_disk_does_not_affect_the_other_destination() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("card.bin");
        let data = sample(40 * 1024 * 1024 + 7);
        fs::write(&source, &data).unwrap();
        let good = dir.path().join("a/clip.bin");

        let out = copy_fan_out_multi_resumable(
            &source,
            vec![
                Box::new(FailsAfter(2)),
                Box::new(LocalWriter::create(&good).unwrap()),
            ],
            ALL,
            None,
            None,
            None,
        )
        .unwrap();

        assert_eq!(out.destinations[0].result, Err("disk full".to_string()));
        assert_eq!(out.destinations[1].result, Ok(()));
        assert!(fs::read(&good).unwrap() == data);
        assert!(!part_path(&good).exists());
    }

    #[test]
    fn a_checkpoint_never_promises_more_than_the_partials_hold() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("card.bin");
        fs::write(&source, sample(70 * 1024 * 1024)).unwrap();
        let dests = [dir.path().join("a/c.bin"), dir.path().join("b/c.bin")];
        let seen = RefCell::new(Vec::new());
        let save = |offset: u64, _: &HashCheckpoint| {
            for dest in &dests {
                assert!(fs::metadata(part_path(dest)).unwrap().len() >= offset);
            }
            seen.borrow_mut().push(offset);
        };

        copy_fan_out_multi_resumable(
            &source,
            dests
                .iter()
                .map(|d| Box::new(LocalWriter::create(d).unwrap()) as Box<dyn DestinationWriter>)
                .collect(),
            ALL,
            None,
            None,
            Some(&save),
        )
        .unwrap();
        assert_eq!(*seen.borrow(), [32 * 1024 * 1024, 64 * 1024 * 1024]);
    }

    #[test]
    fn a_source_error_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out/clip.bin");
        let writers: Vec<Box<dyn DestinationWriter>> =
            vec![Box::new(LocalWriter::create(&dest).unwrap())];
        // Reading a directory fails: at open on Windows, at read on Unix.
        let result = copy_fan_out_multi_resumable(dir.path(), writers, ALL, None, None, None);
        assert!(result.is_err());
        assert!(!dest.exists() && !part_path(&dest).exists());
    }

    #[test]
    fn an_empty_file_is_still_published() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("empty");
        fs::write(&source, b"").unwrap();
        let dest = dir.path().join("out/empty");
        let writers: Vec<Box<dyn DestinationWriter>> =
            vec![Box::new(LocalWriter::create(&dest).unwrap())];
        copy_fan_out_multi_resumable(&source, writers, ALL, None, None, None).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"");
    }

    #[test]
    fn an_existing_partial_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("clip.bin");
        fs::write(part_path(&dest), b"evidence").unwrap();
        assert!(LocalWriter::create(&dest).is_err());
        assert_eq!(fs::read(part_path(&dest)).unwrap(), b"evidence");
    }

    #[test]
    fn resuming_drops_whatever_the_partial_held_after_the_offset() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("clip.bin");
        fs::write(part_path(&dest), b"good-STALE TAIL").unwrap();
        let mut writer = LocalWriter::create_resuming(&dest, 5).unwrap();
        writer.write_chunk(b"end").unwrap();
        writer.finalize().unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"good-end");
    }
}
