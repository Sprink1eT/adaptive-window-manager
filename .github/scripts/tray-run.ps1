# Disposable Windows-hosted checkout, static resources only. No command line paths or running apps.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') {throw 'Only on hosted runners'}
$path='product/app/src-tauri/crates/wm-win/src/selection/native/tabs/resource.rs'
$r=Get-Content -Raw $path
$from=$r.IndexOf('    let _held = hold_local(')
$before=$r.LastIndexOf('    verify_window_identity(hwnd, &identity).ok()?;')
if ($from -lt 0 -or $before -lt $from) { throw 'Resource code changed' }
$fixture=@'

#[cfg(test)]
mod fixed_resources {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    #[link(name="kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(h: *mut core::ffi::c_void, p:*mut u16, n:u32, f:u32) -> u32;
    }
    fn local(path:&str, side:i32) -> Option<Icon> {
        let exe=File::open(path).ok()?;
        let mut b=[0u16;1024];
        let len=unsafe {GetFinalPathNameByHandleW(exe.as_raw_handle(),b.as_mut_ptr(),1024,2)};
        if len==0 ||len>=1024{return None}
        let image=local_image(&String::from_utf16(&b[..len as usize]).ok()?)?;
        let birth=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64/100+116444736000000000;
        // Exercise the exact file-only section, including path checks and both GDI passes.
        BODY
        Some(icon)
    }
    #[test]
    fn static_file_samples_only() {
        let apps = [
            ("Explorer",r"C:\Windows\explorer.exe"),
            ("Edge",r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            ("Chrome",r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            ("Firefox",r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            ("Notepad",r"C:\Windows\System32\notepad.exe"),
            ("PowerShell",r"C:\Program Files\PowerShell\7\pwsh.exe"),
            ("VSCode",r"C:\Program Files\Microsoft VS Code\Code.exe"),
            ("Git",r"C:\Program Files\Git\git-bash.exe"),
        ];
        for (app,path) in apps {
            if !std::path::Path::new(path).is_file(){println!("RESOURCE68 {} missing",app);continue}
            let mut outcome=String::new();
            for side in [14,18,21,28] {
                let result=local(path,side);
                let usable=result.as_ref().is_some_and(|i| {
                    i.rgba.len()==(side*side) as usize && i.rgba.iter().filter(|x| *x>>24>=128).count()>=(side*side/16) as usize && i.rgba.windows(2).any(|pair|pair[0]!=pair[1])
                });
                outcome.push(if usable{'Y'}else if result.is_some(){'B'}else{'-'});
            }
            println!("RESOURCE68 {} {}",app,outcome);
        }
    }
}
'@
Add-Content -Encoding utf8 -Path $path -Value $fixture.Replace('BODY',$r.Substring($from,$before-$from))
cargo test --manifest-path product/app/src-tauri/Cargo.toml --locked -p wm-win --lib fixed_resources::static_file_samples_only -- --nocapture
if ($LASTEXITCODE) {throw 'Sample compile'}
