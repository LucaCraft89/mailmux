#include "flutter_window.h"

#include <dwmapi.h>
#include <flutter/standard_method_codec.h>
#include <shellapi.h>

#include <optional>

#include "flutter/generated_plugin_registrant.h"
#include "resource.h"

namespace {

constexpr UINT kTrayMessage = WM_APP + 2;
constexpr UINT kQuitMessage = WM_APP + 3;
constexpr UINT kTrayId = 1;
constexpr UINT kOpenCommand = 1;
constexpr UINT kQuitCommand = 2;

const flutter::EncodableValue* Find(const flutter::EncodableMap& map,
                                    const char* key) {
  auto it = map.find(flutter::EncodableValue(key));
  return it == map.end() ? nullptr : &it->second;
}

void ReadText(const flutter::EncodableMap& map, const char* key,
              std::wstring* to) {
  const auto* value = Find(map, key);
  const auto* text = value ? std::get_if<std::string>(value) : nullptr;
  if (!text || text->empty()) return;
  const int in = static_cast<int>(text->size());
  const int out =
      ::MultiByteToWideChar(CP_UTF8, 0, text->data(), in, nullptr, 0);
  std::wstring wide(out, L'\0');
  ::MultiByteToWideChar(CP_UTF8, 0, text->data(), in, wide.data(), out);
  *to = wide;
}

}  // namespace

FlutterWindow::FlutterWindow(const flutter::DartProject& project,
                             bool background)
    : project_(project), background_(background) {}

FlutterWindow::~FlutterWindow() {}

bool FlutterWindow::OnCreate() {
  if (!Win32Window::OnCreate()) {
    return false;
  }

  RECT frame = GetClientArea();

  // The size here must match the window dimensions to avoid unnecessary surface
  // creation / destruction in the startup path.
  flutter_controller_ = std::make_unique<flutter::FlutterViewController>(
      frame.right - frame.left, frame.bottom - frame.top, project_);
  // Ensure that basic setup of the controller was successful.
  if (!flutter_controller_->engine() || !flutter_controller_->view()) {
    return false;
  }
  RegisterPlugins(flutter_controller_->engine());
  SetChildContent(flutter_controller_->view()->GetNativeWindow());

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      flutter_controller_->engine()->messenger(), "mailmux/window",
      &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler(
      [this](const auto& call, auto result) { OnCall(call, *result); });

  // The accent colour of Windows.
  device_color_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      flutter_controller_->engine()->messenger(), "mailmux/device_color",
      &flutter::StandardMethodCodec::GetInstance());
  device_color_->SetMethodCallHandler([](const auto&, auto result) {
    DWORD color = 0;
    BOOL opaque = FALSE;
    if (FAILED(DwmGetColorizationColor(&color, &opaque))) {
      result->Success();
    } else {
      result->Success(
          flutter::EncodableValue(static_cast<int64_t>(color & 0xFFFFFF)));
    }
  });

  flutter_controller_->engine()->SetNextFrameCallback([&]() {
    if (!background_) this->Show();
  });

  // Flutter can complete the first frame before the "show window" callback is
  // registered. The following call ensures a frame is pending to ensure the
  // window is shown. It is a no-op if the first frame hasn't completed yet.
  flutter_controller_->ForceRedraw();

  return true;
}

void FlutterWindow::OnCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    flutter::MethodResult<flutter::EncodableValue>& result) {
  const std::string& name = call.method_name();
  if (name == "keepRunning") {
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    if (args) {
      ReadText(*args, "open", &open_label_);
      ReadText(*args, "quit", &quit_label_);
      const auto* on = Find(*args, "on");
      const auto* value = on ? std::get_if<bool>(on) : nullptr;
      keep_running_ = value && *value;
      if (keep_running_) {
        AddTrayIcon();
      } else {
        RemoveTrayIcon();
      }
    }
  } else if (name == "show") {
    ShowToUser();
  } else if (name == "quit") {
    // Not from within a call of the engine that ends with the window.
    ::PostMessageW(GetHandle(), kQuitMessage, 0, 0);
  } else {
    result.NotImplemented();
    return;
  }
  result.Success();
}

void FlutterWindow::ShowToUser() {
  background_ = false;
  HWND window = GetHandle();
  ::ShowWindow(window, ::IsIconic(window) ? SW_RESTORE : SW_SHOW);
  ::SetForegroundWindow(window);
}

void FlutterWindow::AddTrayIcon() {
  NOTIFYICONDATAW icon = {};
  icon.cbSize = sizeof(icon);
  icon.hWnd = GetHandle();
  icon.uID = kTrayId;
  icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
  icon.uCallbackMessage = kTrayMessage;
  icon.hIcon =
      ::LoadIconW(::GetModuleHandleW(nullptr), MAKEINTRESOURCEW(IDI_APP_ICON));
  ::wcscpy_s(icon.szTip, L"Mailmux");
  ::Shell_NotifyIconW(NIM_ADD, &icon);
}

void FlutterWindow::RemoveTrayIcon() {
  NOTIFYICONDATAW icon = {};
  icon.cbSize = sizeof(icon);
  icon.hWnd = GetHandle();
  icon.uID = kTrayId;
  ::Shell_NotifyIconW(NIM_DELETE, &icon);
}

void FlutterWindow::ShowTrayMenu() {
  HWND window = GetHandle();
  HMENU menu = ::CreatePopupMenu();
  ::AppendMenuW(menu, MF_STRING, kOpenCommand, open_label_.c_str());
  ::AppendMenuW(menu, MF_STRING, kQuitCommand, quit_label_.c_str());
  POINT at;
  ::GetCursorPos(&at);
  // Without this the menu stays when the user clicks elsewhere.
  ::SetForegroundWindow(window);
  const int command =
      ::TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                       at.x, at.y, 0, window, nullptr);
  ::DestroyMenu(menu);
  if (command == kOpenCommand) {
    ShowToUser();
  } else if (command == kQuitCommand) {
    ::PostMessageW(window, kQuitMessage, 0, 0);
  }
}

void FlutterWindow::OnDestroy() {
  RemoveTrayIcon();
  channel_ = nullptr;
  device_color_ = nullptr;
  if (flutter_controller_) {
    flutter_controller_ = nullptr;
  }

  Win32Window::OnDestroy();
}

LRESULT
FlutterWindow::MessageHandler(HWND hwnd, UINT const message,
                              WPARAM const wparam,
                              LPARAM const lparam) noexcept {
  // Before Flutter, which would end the app.
  if (message == WM_CLOSE && keep_running_) {
    ::ShowWindow(hwnd, SW_HIDE);
    return 0;
  }
  if (message == taskbar_created_ && keep_running_) {
    AddTrayIcon();
  }
  switch (message) {
    case kShowWindowMessage:
      ShowToUser();
      return 0;
    case kQuitMessage:
      ::DestroyWindow(hwnd);
      return 0;
    case kTrayMessage:
      if (lparam == WM_LBUTTONUP) {
        ShowToUser();
      } else if (lparam == WM_RBUTTONUP) {
        ShowTrayMenu();
      }
      return 0;
  }

  // Give Flutter, including plugins, an opportunity to handle window messages.
  if (flutter_controller_) {
    std::optional<LRESULT> result =
        flutter_controller_->HandleTopLevelWindowProc(hwnd, message, wparam,
                                                      lparam);
    if (result) {
      return *result;
    }
  }

  switch (message) {
    case WM_FONTCHANGE:
      flutter_controller_->engine()->ReloadSystemFonts();
      break;
  }

  return Win32Window::MessageHandler(hwnd, message, wparam, lparam);
}
