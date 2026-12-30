#include <windows.h>
#include <shlobj.h>
#include <shlguid.h>
#include <wrl/client.h>
using Microsoft::WRL::ComPtr;

// Query the selected shell browser, not a desktop-wide or foreground service.
extern "C" __declspec(dllexport) HWND WINAPI ActiveView(IUnknown* tab) {
    ComPtr<IServiceProvider> services;
    ComPtr<IShellBrowser> browser;
    ComPtr<IShellView> view;
    HWND child = nullptr;
    if (!tab || FAILED(tab->QueryInterface(IID_PPV_ARGS(&services))) || !services ||
        FAILED(services->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&browser))) || !browser ||
        FAILED(browser->QueryActiveShellView(&view)) || !view || FAILED(view->GetWindow(&child)))
        return nullptr;
    return child;
}
