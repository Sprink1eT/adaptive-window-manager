// #400 手动实验。只启动同一个二进制的宿主模式，句柄仅经私有管道传递。
mod host;

use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    mem::size_of,
    os::windows::process::CommandExt,
    process::{Child, Command, ExitCode, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
    System::{
        StationsAndDesktops::*,
        SystemInformation::GetTickCount64,
        Threading::{GetCurrentThreadId, CREATE_NO_WINDOW},
    },
    UI::{Controls::*, HiDpi::*, WindowsAndMessaging::*},
};

type Check<T = ()> = Result<T, u8>;
const PMV2: DPI_AWARENESS_CONTEXT = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
const STAGES: u8 = 11;
// 读取窗口先截止，给宿主处理最后一次限时消息和回收窗口留出余量。
const FRESH_MS: i64 = 1000;

fn require(ok: bool, code: u8) -> Check {
    ok.then_some(()).ok_or(code)
}

unsafe fn object_name(h: HANDLE, expected: &str) -> bool {
    let mut name = [0u16; 64];
    let mut bytes = 0;
    !h.is_null()
        && GetUserObjectInformationW(h, UOI_NAME, name.as_mut_ptr().cast(), 128, &mut bytes) != 0
        && name
            .into_iter()
            .take_while(|c| *c != 0)
            .eq(expected.encode_utf16())
}

unsafe fn isolated() -> Check {
    let name = env::var("AWM_TEST_DESKTOP").map_err(|_| 10)?;
    require(
        name.len() == 38
            && name.starts_with("AWM400")
            && name[6..].bytes().all(|b| b.is_ascii_hexdigit()),
        10,
    )?;
    let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
    require(!input.is_null(), 11)?;
    let ok = object_name(GetProcessWindowStation(), "WinSta0")
        && object_name(GetThreadDesktop(GetCurrentThreadId()), &name)
        && object_name(input, &name);
    require(CloseDesktop(input) != 0 && ok, 12)
}

#[derive(Clone, Copy)]
struct Target {
    root: HWND,
    list: HWND,
    pid: u32,
    tid: u32,
}

impl Target {
    unsafe fn owns(&self, hwnd: HWND, class: &str) -> bool {
        let mut pid = 0;
        let mut buf = [0; 64];
        if hwnd.is_null()
            || self.tid == 0
            || GetWindowThreadProcessId(hwnd, &mut pid) != self.tid
            || pid != self.pid
        {
            return false;
        }
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        n > 0
            && buf[..n as usize].iter().copied().eq(class.encode_utf16())
            && IsWindowVisible(hwnd) != 0
            && AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(hwnd), PMV2) != 0
    }

    unsafe fn verify(&self) -> Check {
        isolated()?;
        require(
            self.owns(self.root, "AWM400Report") && self.owns(self.list, "SysListView32"),
            30,
        )?;
        require(GetParent(self.list) == self.root, 31)?;
        require(
            GetWindowLongW(self.list, GWL_STYLE) as u32 & LVS_TYPEMASK == LVS_REPORT,
            32,
        )
    }

    unsafe fn live(&self, child: &mut Child, since: i64) -> Check {
        require(child.try_wait().map_err(|_| 33)?.is_none(), 33)?;
        self.verify()?;
        require(
            (0..FRESH_MS).contains(&(GetTickCount64() as i64 - since)),
            34,
        )
    }

    unsafe fn sample(&self, child: &mut Child, since: i64) -> Check<([i64; 11], i64)> {
        let timer = Instant::now();
        self.live(child, since)?;
        let mut outer = RECT::default();
        let mut visible = RECT::default();
        let mut client = RECT::default();
        require(
            GetWindowRect(self.root, &mut outer) != 0 && GetClientRect(self.list, &mut client) != 0,
            40,
        )?;
        require(
            DwmGetWindowAttribute(
                self.root,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut visible as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) == 0,
            41,
        )?;
        let widths = [
            outer.right - outer.left,
            visible.right - visible.left,
            client.right - client.left,
        ];
        require(widths.iter().all(|&w| w > 0), 42)?;

        // 滚动条消失后不沿用可能滞留的范围。-1 代表没有采样，不能推断缺口为零。
        let style = GetWindowLongW(self.list, GWL_STYLE) as u32;
        require(style & WS_VISIBLE != 0, 43)?;
        let bar = style & WS_HSCROLL != 0;
        let mut range = [-1; 4];
        if bar {
            let mut info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                ..Default::default()
            };
            require(GetScrollInfo(self.list, SB_HORZ, &mut info) != 0, 44)?;
            range = [
                info.nMin as i64,
                info.nMax as i64,
                info.nPage as i64,
                info.nPos as i64,
            ];
        }

        // 三个索引来自自建夹具。唯一的跨进程控件消息没有指针，也不取文本。
        let mut cols = [0; 3];
        for (i, width) in cols.iter_mut().enumerate() {
            self.live(child, since)?;
            let mut value = 0;
            require(
                SendMessageTimeoutW(
                    self.list,
                    LVM_GETCOLUMNWIDTH,
                    i,
                    0,
                    SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                    150,
                    &mut value,
                ) != 0
                    && (1..=4096).contains(&value),
                45,
            )?;
            *width = value as i64;
        }
        self.live(child, since)?;
        let [outer, visible, client] = widths.map(i64::from);
        let [min, max, page, pos] = range;
        let [a, b, c] = cols;
        Ok((
            [
                outer, visible, client, bar as i64, min, max, page, pos, a, b, c,
            ],
            timer.elapsed().as_micros() as i64,
        ))
    }
}

// 仅解析本进程创建的匿名管道。单个数字是宿主提前退出的阶段码。
fn frame<const N: usize>(input: &mut impl BufRead) -> Check<[i64; N]> {
    let mut line = String::new();
    input.read_line(&mut line).map_err(|_| 20)?;
    let fields: Vec<_> = line
        .split_ascii_whitespace()
        .map(str::parse::<i64>)
        .collect::<Result<_, _>>()
        .map_err(|_| 20)?;
    if let [code @ 10..=99] = fields.as_slice() {
        return Err(*code as u8);
    }
    fields.try_into().map_err(|_| 20)
}

unsafe fn collect(child: &mut Child) -> Check<String> {
    let mut input = BufReader::new(child.stdout.take().ok_or(21)?);
    let mut ack = child.stdin.take().ok_or(21)?;
    let mut rows = String::new();
    for stage in 0..STAGES {
        let [id, tid, root, list, since] = frame(&mut input)?;
        require(id == i64::from(stage), 22)?;
        let target = Target {
            root: root as HWND,
            list: list as HWND,
            pid: child.id(),
            tid: tid as u32,
        };
        let (a, us1) = target.sample(child, since)?;
        thread::sleep(Duration::from_millis(50));
        let (b, us2) = target.sample(child, since)?;
        require(a == b, 23)?;

        // 宿主收到本阶段确认后才交出独立几何判断并切换夹具。
        ack.write_all(&[stage]).map_err(|_| 24)?;
        let [proof_id, layout, left, right, client, fits] = frame(&mut input)?;
        require(proof_id == id && client == a[2], 25)?;
        let values = [id, layout]
            .into_iter()
            .chain(a)
            .chain([left, right, client, fits, us1, us2]);
        rows.push_str(&values.map(|n| n.to_string()).collect::<Vec<_>>().join(" "));
        rows.push('\n');
    }
    Ok(rows)
}

unsafe fn reader() -> Check {
    let mut child = Command::new(env::current_exe().map_err(|_| 26)?)
        .arg("host")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| 26)?;
    let rows = collect(&mut child);
    // 失败时关闭管道。宿主发现断开即销毁自建窗口，外层另有 90 秒硬限。
    let status = child.wait().map_err(|_| 27)?;
    let rows = rows?;
    require(status.success(), 27)?;
    isolated()?;
    fs::write(env::var_os("AWM_TEST_RECEIPT").ok_or(28)?, rows).map_err(|_| 28)
}

unsafe fn run(is_host: bool) -> Check {
    for (key, value) in [
        ("GITHUB_ACTIONS", "true"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_EVENT_NAME", "workflow_dispatch"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", "refs/heads/codex/400-native-width-check"),
    ] {
        require(env::var(key).as_deref() == Ok(value), 13)?;
    }
    require(!SetThreadDpiAwarenessContext(PMV2).is_null(), 14)?;
    isolated()?;
    if is_host {
        host::run()
    } else {
        reader()
    }
}

fn main() -> ExitCode {
    let is_host = match env::args().nth(1).as_deref() {
        Some("host") => true,
        Some("reader") => false,
        _ => return ExitCode::from(15),
    };
    match unsafe { run(is_host) } {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => {
            if is_host {
                let _ = writeln!(std::io::stdout(), "{code}");
            }
            ExitCode::from(code)
        }
    }
}
