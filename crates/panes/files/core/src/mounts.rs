//! What is mounted, as the kernel lists it in `/proc/self/mountinfo`.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

/// The kernel's list of what is mounted, for this process.
pub const MOUNT_TABLE: &str = "/proc/self/mountinfo";

/// One thing mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    /// The device's number, as `8:17`. Some file systems (btrfs) give one of
    /// their own, which is no device's.
    pub device: String,
    /// Where it is mounted.
    pub at: PathBuf,
    /// The kind of file system: `ext4`, `vfat`.
    pub fs: String,
    /// What is mounted, as the file system says it: `/dev/sdb1`, or a word
    /// of its own where it is on no device.
    pub source: PathBuf,
}

/// Everything mounted now, in the order it was.
pub fn mounts() -> io::Result<Vec<Mount>> {
    Ok(read_mounts(&std::fs::read(MOUNT_TABLE)?))
}

/// What `text`, the kernel's list, says is mounted. A line that is not as
/// `proc_pid_mountinfo(5)` has it is passed over.
pub fn read_mounts(text: &[u8]) -> Vec<Mount> {
    text.split(|&byte| byte == b'\n')
        .filter_map(read_mount)
        .collect()
}

/// `36 35 98:0 /root /at options... - ext4 /dev/sda1 options`, any number of
/// fields being before the dash.
fn read_mount(line: &[u8]) -> Option<Mount> {
    let word = |field: &[u8]| String::from_utf8_lossy(field).into_owned();
    let path = |field| PathBuf::from(OsString::from_vec(unescape_octal(field)));
    let mut fields = line.split(|&byte| byte == b' ');
    let device = word(fields.nth(2)?);
    let at = fields.nth(1).filter(|at| at.starts_with(b"/"))?;
    let mut after = fields.skip_while(|field| *field != b"-").skip(1);
    Some(Mount {
        device,
        at: path(at),
        fs: word(after.next()?),
        source: path(after.next()?),
    })
}

/// `field` with each `\NNN`, three octal digits, made the byte it stands for.
fn unescape_octal(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, after)) = rest.split_first() {
        let code = after
            .get(..3)
            .filter(|digits| byte == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d)))
            .and_then(|digits| {
                let value = digits.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0'));
                u8::try_from(value).ok()
            });
        match code {
            Some(code) => {
                out.push(code);
                rest = &after[3..];
            }
            None => {
                out.push(byte);
                rest = after;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mount_is_read_with_its_escapes_undone() {
        let text = br"22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
811 22 259:2 /home /home rw,nosuid - ext4 /dev/nvme0n1p2 rw
836 22 0:24 / /tmp rw shared:2 master:1 - tmpfs tmpfs rw
900 22 8:17 / /media/my\040disk rw - vfat /dev/sdb1 rw
901 22 8:18 / /media/back\134slash rw - vfat /dev/sdb2 rw
902 22 8:19 / /media/cut

";
        let mounts = read_mounts(text);
        let at: Vec<_> = mounts.iter().map(|mount| mount.at.clone()).collect();
        assert_eq!(
            at,
            ["/", "/home", "/tmp", "/media/my disk", r"/media/back\slash"].map(PathBuf::from)
        );
        assert_eq!(
            mounts[3],
            Mount {
                device: "8:17".into(),
                at: "/media/my disk".into(),
                fs: "vfat".into(),
                source: "/dev/sdb1".into(),
            }
        );
        assert_eq!(mounts[2].fs, "tmpfs", "past any number of fields");
        assert_eq!(unescape_octal(br"a\040b\04"), br"a b\04");
        assert_eq!(unescape_octal(br"\777\08"), br"\777\08");
    }
}
