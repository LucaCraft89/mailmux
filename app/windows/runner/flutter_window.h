#ifndef RUNNER_FLUTTER_WINDOW_H_
#define RUNNER_FLUTTER_WINDOW_H_

#include <flutter/dart_project.h>
#include <flutter/encodable_value.h>
#include <flutter/flutter_view_controller.h>
#include <flutter/method_channel.h>

#include <memory>
#include <string>

#include "win32_window.h"

// Sent by a second start of the app: show the window.
constexpr UINT kShowWindowMessage = WM_APP + 1;

// A window that hosts a Flutter view, and that can stay hidden behind an icon
// beside the clock.
class FlutterWindow : public Win32Window {
 public:
  // Creates a new FlutterWindow hosting a Flutter view running |project|.
  // With |background| the window stays hidden until it is asked for.
  FlutterWindow(const flutter::DartProject& project, bool background);
  virtual ~FlutterWindow();

 protected:
  // Win32Window:
  bool OnCreate() override;
  void OnDestroy() override;
  LRESULT MessageHandler(HWND window, UINT const message, WPARAM const wparam,
                         LPARAM const lparam) noexcept override;

 private:
  // The project to run.
  flutter::DartProject project_;

  // The Flutter instance hosted by this window.
  std::unique_ptr<flutter::FlutterViewController> flutter_controller_;

  // Handles the channel "mailmux/window": keepRunning, show, quit.
  void OnCall(const flutter::MethodCall<flutter::EncodableValue>& call,
              flutter::MethodResult<flutter::EncodableValue>& result);
  void ShowToUser();
  void AddTrayIcon();
  void RemoveTrayIcon();
  void ShowTrayMenu();

  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>>
      device_color_;
  bool background_;
  // Closing the window hides it.
  bool keep_running_ = false;
  std::wstring open_label_ = L"Open Mailmux";
  std::wstring quit_label_ = L"Quit Mailmux";
  // Explorer sends it when it has started again and forgot its icons.
  const UINT taskbar_created_ = ::RegisterWindowMessageW(L"TaskbarCreated");
};

#endif  // RUNNER_FLUTTER_WINDOW_H_
