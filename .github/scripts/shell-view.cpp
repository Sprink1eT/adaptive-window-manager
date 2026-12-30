#include <chrono>
#include <cstring>
#include <windows.h>
#include <shlobj.h>
#include <shlguid.h>
#include <wrl/client.h>
using Microsoft::WRL::ComPtr;

// Query the selected shell browser, not a desktop-wide or foreground service.
extern "C" __declspec(dllexport) HWND WINAPI ActiveView(IUnknown* tab, UINT* mode) {
    ComPtr<IServiceProvider> services;
    ComPtr<IShellBrowser> browser;
    ComPtr<IShellView> view;
    HWND child = nullptr;
    if (!tab || FAILED(tab->QueryInterface(IID_PPV_ARGS(&services))) || !services ||
        FAILED(services->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&browser))) || !browser ||
        FAILED(browser->QueryActiveShellView(&view)) || !view || FAILED(view->GetWindow(&child)))
        return nullptr;
    ComPtr<IFolderView> folder;
    int count = 0;
    if (FAILED(view.As(&folder)) || !folder || FAILED(folder->GetCurrentViewMode(mode)) ||
        *mode == static_cast<UINT>(FVM_AUTO) || FAILED(folder->ItemCount(SVGIO_ALLVIEW, &count)) || count != 32)
        return nullptr;
    return child;
}

#include <dwmapi.h>
struct Frame {
    RECT outer, visible, work;
    UINT show, dpi;
    DWORD input;
    FILETIME created;
    HWND focus;
};

static DWORD integrity(HANDLE process) {
    HANDLE token = nullptr;
    if (!OpenProcessToken(process, TOKEN_QUERY, &token)) return 0;
    alignas(TOKEN_MANDATORY_LABEL) BYTE buf[sizeof(TOKEN_MANDATORY_LABEL)+SECURITY_MAX_SID_SIZE];
    DWORD size;
    BOOL ok = GetTokenInformation(token, TokenIntegrityLevel, buf, sizeof(buf), &size);
    CloseHandle(token);
    if (!ok) return 0;
    PSID sid = reinterpret_cast<TOKEN_MANDATORY_LABEL*>(buf)->Label.Sid;
    if (!IsValidSid(sid) || !*GetSidSubAuthorityCount(sid)) return 0;
    return *GetSidSubAuthority(sid, *GetSidSubAuthorityCount(sid) - 1);
}

extern "C" __declspec(dllexport) UINT WINAPI ReadFrame(HWND w, DWORD pid, Frame* frame) {
    DWORD actual, affinity, cloaked;
    DWORD tid = GetWindowThreadProcessId(w, &actual);
    if (!tid || actual != pid || GetAncestor(w, GA_ROOTOWNER) != w || !IsWindowVisible(w) ||
        !IsWindowEnabled(w) || IsHungAppWindow(w) || IsIconic(w) || IsZoomed(w) ||
        !(GetWindowLongPtrW(w, GWL_STYLE) & WS_THICKFRAME)) return 1;
    if (!GetWindowDisplayAffinity(w, &affinity) || affinity != WDA_NONE ||
        FAILED(DwmGetWindowAttribute(w, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) || cloaked) return 2;
    HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return 3;
    FILETIME exit, kernel, user;
    DWORD level = integrity(process);
    BOOL ok = GetProcessTimes(process, &frame->created, &exit, &kernel, &user);
    CloseHandle(process);
    if (!ok || !level || level > integrity(GetCurrentProcess())) return 3;

    GUITHREADINFO gui = {sizeof(gui)};
    LASTINPUTINFO last = {sizeof(last)};
    MONITORINFO monitor = {sizeof(monitor)};
    WINDOWPLACEMENT place = {sizeof(place)};
    if (!GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONULL), &monitor) ||
        !GetWindowPlacement(w, &place) || place.showCmd != SW_SHOWNORMAL ||
        !GetWindowRect(w, &frame->outer) ||
        FAILED(DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &frame->visible, sizeof(RECT))) ||
        !(frame->dpi = GetDpiForWindow(w))) return 4;
    if (GetForegroundWindow() != w || !GetGUIThreadInfo(tid, &gui) || gui.hwndActive != w ||
        !gui.hwndFocus || GetAncestor(gui.hwndFocus, GA_ROOT) != w ||
        gui.hwndCapture || gui.hwndMoveSize || gui.hwndMenuOwner ||
        (gui.flags & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)) ||
        (GetAsyncKeyState(VK_LBUTTON) & 0x8000) || (GetAsyncKeyState(VK_RBUTTON) & 0x8000) ||
        !GetLastInputInfo(&last)) return 5;
    frame->work = monitor.rcWork;
    frame->show = place.showCmd;
    frame->input = last.dwTime;
    frame->focus = gui.hwndFocus;
    return 0;
}

// Isolated measurement of the reported geometry limits, not authorization.
// Seed and deadline follow smart_tray/minimum/native.rs. WM_GETMINMAXINFO is
// marshalled by Windows for this separate process.
static MINMAXINFO metrics(UINT dpi) {
    auto pair = [dpi](int x, int y) {
        return POINT{GetSystemMetricsForDpi(x, dpi), GetSystemMetricsForDpi(y, dpi)};
    };
    MINMAXINFO m{};
    m.ptMinTrackSize = pair(SM_CXMINTRACK, SM_CYMINTRACK);
    m.ptMaxTrackSize = pair(SM_CXMAXTRACK, SM_CYMAXTRACK);
    m.ptMaxSize = pair(SM_CXMAXIMIZED, SM_CYMAXIMIZED);
    return m;
}

extern "C" __declspec(dllexport) UINT WINAPI LimitCheck(HWND w, DWORD pid, int width, int height,
        int goalWidth, int goalHeight, POINT* system, POINT* reported) {
    DWORD actual = 0;
    if (!GetWindowThreadProcessId(w, &actual) || actual != pid || actual == GetCurrentProcessId() ||
        GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(w)) != DPI_AWARENESS_PER_MONITOR_AWARE ||
        GetDpiForWindow(w) != 96) return 1;
    MINMAXINFO seed = metrics(96), info = seed;
    if (seed.ptMinTrackSize.x <= 0 || seed.ptMinTrackSize.y <= 0 || seed.ptMaxTrackSize.x <= 0 ||
        seed.ptMaxTrackSize.y <= 0 || seed.ptMaxSize.x <= 0 || seed.ptMaxSize.y <= 0) return 2;
    DWORD_PTR result = ~DWORD_PTR(0);
    auto start = std::chrono::steady_clock::now();
    if (!SendMessageTimeoutW(w, WM_GETMINMAXINFO, 0, reinterpret_cast<LPARAM>(&info),
        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 80, &result) ||
        std::chrono::steady_clock::now() - start > std::chrono::milliseconds(80) || result != 0) return 3;
    MINMAXINFO next = metrics(96);
    if (std::memcmp(&seed, &next, sizeof(seed)) || GetDpiForWindow(w) != 96 ||
        GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(w)) != DPI_AWARENESS_PER_MONITOR_AWARE)
        return 4;
    *system = seed.ptMinTrackSize;
    *reported = info.ptMinTrackSize;
    if (reported->x < system->x || reported->y < system->y ||
        reported->x > width || reported->y > height ||
        info.ptMaxTrackSize.x < width || info.ptMaxTrackSize.y < height ||
        info.ptMaxTrackSize.x < goalWidth || info.ptMaxTrackSize.y < goalHeight) return 5;
    if (goalWidth < width && (reported->x == system->x || 10LL * goalWidth < 11LL * reported->x)) return 6;
    if (goalHeight < height && (reported->y == system->y || 10LL * goalHeight < 11LL * reported->y)) return 7;
    return 0;
}
