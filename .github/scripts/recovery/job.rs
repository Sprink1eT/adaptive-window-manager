use crate::{platform::*, Result};
use std::{path::Path, time::Instant};
pub struct Job {
    handle: Owned,
    _launcher: Owned,
    born: u64,
}
pub struct Target {
    pub h: H,
    pub pid: u32,
    pub tid: u32,
    pub process: Owned,
    pub born: u64,
    pub job: H,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
impl Job {
    pub fn new(args: &[String], size: [u32; 2], normal: bool) -> Result<Self> {
        unsafe {
            ok(
                !args.is_empty()
                    && Path::new(&args[0]).is_absolute()
                    && args.iter().all(|s| !s.contains('"') && !s.ends_with('\\')),
                "args",
            )?;
            let h = CreateJobObjectW(0, 0);
            ok(h != 0, "job")?;
            let handle = Owned(h);
            let mut limit = [0u64; 18];
            limit[2] = 0x2000;
            ok(
                SetInformationJobObject(h, 9, limit.as_ptr().cast(), 144) != 0,
                "limit",
            )?;
            let mut si = [0u64; 13];
            si[0] = 104;
            // Public STARTUPINFO only. A GUI may freely ignore these hints.
            if size != [0, 0] {
                ok(size.iter().all(|n| (240..=1600).contains(n)), "initial")?;
                si[4] = 14 | (14 << 32);
                si[5] = size[0] as u64 | ((size[1] as u64) << 32);
                si[7] = 6 << 32; // STARTF_USEPOSITION | STARTF_USESIZE
                if normal {
                    si[7] |= 1 << 32; // STARTF_USESHOWWINDOW
                    si[8] = 1; // SW_SHOWNORMAL on creation, no live state change
                }
            }
            let mut pi = Proc::default();
            let mut cmd = wide(
                &args
                    .iter()
                    .map(|s| format!("\"{s}\""))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            ok(
                CreateProcessW(
                    wide(&args[0]).as_ptr(),
                    cmd.as_mut_ptr(),
                    0,
                    0,
                    0,
                    4,
                    0,
                    0,
                    si.as_mut_ptr().cast(),
                    &mut pi,
                ) != 0,
                "launch",
            )?;
            let proc = Owned(pi.process);
            let t = Owned(pi.thread);
            if AssignProcessToJobObject(h, proc.0) == 0 {
                TerminateProcess(proc.0, 1);
                WaitForSingleObject(proc.0, 1000);
                return Err("assign");
            }
            let born = birth(proc.0)?;
            peer(proc.0)?;
            ok(ResumeThread(t.0) == 1, "resume")?;
            Ok(Job {
                handle,
                _launcher: proc,
                born,
            })
        }
    }
    fn windows(&self) -> Result<Vec<H>> {
        unsafe {
            let mut buf = [0usize; 257];
            ok(
                QueryInformationJobObject(self.handle.0, 3, buf.as_mut_ptr().cast(), 2056, 0) != 0,
                "members",
            )?;
            let n = buf[0] >> 32;
            ok(n > 0 && n <= 256, "no-owner")?;
            struct Scan<'a> {
                pids: &'a [usize],
                out: Vec<usize>,
            }
            unsafe extern "system" fn visit(h: H, p: H) -> i32 {
                let s = &mut *(p as *mut Scan);
                if s.pids.contains(&(owner(h).0 as usize))
                    && IsWindowVisible(h) != 0
                    && GetWindow(h, 4) == 0
                {
                    s.out.push(h)
                }
                1
            }
            let mut scan = Scan {
                pids: &buf[1..=n],
                out: vec![],
            };
            ok(
                EnumWindows(visit, &mut scan as *mut Scan as usize) != 0,
                "scan",
            )?;
            Ok(scan.out)
        }
    }
    pub fn target(&self, exe: &str, fast: bool) -> Result<Target> {
        unsafe {
            let start = Instant::now();
            let mut since = Instant::now();
            let mut last = 0;
            let mut sizes: Vec<[i32; 2]> = Vec::new();
            let mut epochs = 0;
            let mut first = 0;
            let mut previous = None;
            // Allow time for cold application setup as well as the fixed observation window.
            while start.elapsed().as_secs() < 46 {
                pause(45);
                let all = self.windows()?;
                // A helper popup may be visible without being a second usable
                // app frame. In a multi-window tree require exactly one normal
                // frame and require it to be active. Do not fall back to size.
                let wins: Vec<_> = all
                    .iter()
                    .copied()
                    .filter(|&h| {
                        let ex = GetWindowLongW(h, -20);
                        ex & (0x80 | 0x8000000) == 0
                    })
                    .collect();
                let counts = (all.len(), wins.len());
                if previous != Some(counts) {
                    println!("LAB ROOTS {} {}", counts.0, counts.1);
                    previous = Some(counts)
                }
                if wins.len() != 1
                    || all.len() > 1
                        && (wins[0] != GetForegroundWindow()
                            || GetWindowLongW(wins[0], -16) & 0xc40000 != 0xc40000)
                {
                    last = 0;
                    continue;
                }
                let h = wins[0];
                if h != last {
                    last = h;
                    since = Instant::now();
                    epochs += 1;
                    first = start.elapsed().as_millis();
                    println!("LAB FOUND {epochs} {first}");
                    sizes.clear();
                }
                let (pid, tid) = owner(h);
                let p = OpenProcess(0x101400, 0, pid);
                ok(p != 0, "owner-process")?;
                let process = Owned(p);
                let born = birth(p)?;
                let mut is_in = 0;
                ok(
                    born >= self.born
                        && IsProcessInJob(p, self.handle.0, &mut is_in) != 0
                        && is_in != 0,
                    "foreign",
                )?;
                peer(p)?;
                let mut path = [0u16; 32768];
                let mut len = 32768;
                ok(
                    QueryFullProcessImageNameW(p, 0, path.as_mut_ptr(), &mut len) != 0,
                    "image",
                )?;
                let actual = String::from_utf16_lossy(&path[..len as usize]);
                ok(
                    std::fs::canonicalize(actual).map_err(|_| "image")?
                        == std::fs::canonicalize(exe).map_err(|_| "image")?,
                    "wrong-image",
                )?;
                let target = Target {
                    h,
                    pid,
                    tid,
                    process,
                    born,
                    job: self.handle.0,
                };
                // Record only an isolated, verified frame. Polls are not proof of all pre-show history.
                if since.elapsed().as_millis() < if fast { 180 } else { 11_000 } {
                    if let Ok(s) = target.state() {
                        sizes.push(s.size());
                    }
                    continue;
                }
                let a = sizes.first().copied().unwrap_or_default();
                let b = sizes.iter().map(|z| z[0]).max().unwrap_or_default();
                let c = sizes.iter().map(|z| z[1]).max().unwrap_or_default();
                println!(
                    "LAB EARLY {epochs} {first} {} {} {} {b} {c} {}",
                    sizes.len(),
                    a[0],
                    a[1],
                    start.elapsed().as_millis()
                );
                return Ok(target);
            }
            Err("no-single-window")
        }
    }
    pub fn finish(&self) -> Result<()> {
        unsafe {
            ok(TerminateJobObject(self.handle.0, 0) != 0, "terminate")?;
            let mut stats = [0u64; 6];
            for _ in 0..60 {
                ok(
                    QueryInformationJobObject(self.handle.0, 1, stats.as_mut_ptr().cast(), 48, 0)
                        != 0,
                    "stats",
                )?;
                if stats[5] as u32 == 0 {
                    return Ok(());
                }
                pause(40);
            }
            Err("leak")
        }
    }
}

type Peers = std::collections::HashMap<u32, (Owned, u64)>;
impl Target {
    // A WebView may return its provider from an embedded process. Never accept
    // it by PID alone. No child PID, handle or RuntimeId is written to logs.
    pub fn peers(&self) -> Result<Peers> {
        let mut out = Peers::new();
        unsafe {
            let mut buf = [0usize; 257];
            ok(
                QueryInformationJobObject(self.job, 3, buf.as_mut_ptr().cast(), 2056, 0) != 0,
                "cohort",
            )?;
            let n = buf[0] >> 32;
            ok(n > 0 && n <= 256, "cohort-size")?;
            for &id in &buf[1..=n] {
                if id == self.pid as usize {
                    continue;
                }
                let h = OpenProcess(0x101400, 0, id as u32);
                if h == 0 {
                    continue;
                }
                let proc = Owned(h);
                let mut inside = 0;
                let Ok(b) = birth(h) else { continue };
                if b >= self.born
                    && IsProcessInJob(h, self.job, &mut inside) != 0
                    && inside != 0
                    && peer(h).is_ok()
                {
                    out.insert(id as u32, (proc, b));
                }
            }
        }
        Ok(out)
    }
    pub fn check_peers(&self, peers: &Peers, nodes: &[crate::model::Node]) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for node in nodes.iter().filter(|n| n.foreign) {
            let k = (*node.id.last().ok_or("no-peer-id")?) as u32;
            if !seen.insert(k) {
                continue;
            }
            let (h, b) = peers.get(&k).ok_or("peer")?;
            let mut inside = 0;
            ok(
                birth(h.0)? == *b
                    && unsafe { IsProcessInJob(h.0, self.job, &mut inside) } != 0
                    && inside != 0,
                "peer-changed",
            )?;
            peer(h.0)?;
        }
        Ok(())
    }
}
