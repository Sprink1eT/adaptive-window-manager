// Use the shell provider's context action for the named icon. No mouse or key input.
#include <windows.h>
#include <uiautomation.h>
#include <wrl/client.h>
#include <string>
#include <algorithm>
using Microsoft::WRL::ComPtr;

int wmain() {
    wchar_t hosted[32]={};
    if (!GetEnvironmentVariableW(L"RUNNER_ENVIRONMENT",hosted,32)||wcscmp(hosted,L"github-hosted")) return 1;
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 2;
    ComPtr<IUIAutomation> uia;
    if (FAILED(CoCreateInstance(__uuidof(CUIAutomation8),nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&uia)))) return 3;
    DWORD owner=0;
    GetWindowThreadProcessId(FindWindowW(L"Shell_TrayWnd",nullptr),&owner);
    if (!owner) return 4;
    ComPtr<IUIAutomationCondition> any;
    if (FAILED(uia->CreateTrueCondition(&any)))return 5;
    for(auto cls : {L"Shell_TrayWnd",L"NotifyIconOverflowWindow",L"TopLevelWindowForOverflowXamlIsland"}) {
        auto h=FindWindowW(cls,nullptr);
        DWORD pid=0;
        if (!h||!IsWindowVisible(h)||!GetWindowThreadProcessId(h,&pid)||pid!=owner)continue;
        ComPtr<IUIAutomationElement> root;
        ComPtr<IUIAutomationElementArray> nodes;
        if (FAILED(uia->ElementFromHandle(h,&root))||!root||FAILED(root->FindAll(TreeScope_Descendants,any.Get(),&nodes))||!nodes)continue;
        int count=0;nodes->get_Length(&count);
        for(int i=0;i<count;++i) {
            ComPtr<IUIAutomationElement> item;
            if (FAILED(nodes->GetElement(i,&item))||!item)continue;
            BOOL off=TRUE;
            int proc=0;
            if(FAILED(item->get_CurrentProcessId(&proc))||proc!=owner||FAILED(item->get_CurrentIsOffscreen(&off))||off)continue;
            BSTR name=nullptr;
            if(FAILED(item->get_CurrentName(&name))||!name)continue;
            std::wstring n(name);SysFreeString(name);
            n.erase(std::remove(n.begin(),n.end(),L' '),n.end());
            if(n.find(L"适窗·左键打开，右键可找到原生面板或退出")==std::wstring::npos)continue;
            ComPtr<IUIAutomationElement3> ext;
            if(FAILED(item.As(&ext)))return 6;
            return SUCCEEDED(ext->ShowContextMenu())?0:7;
        }
    }
    return 8;
}
