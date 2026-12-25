#ifndef RUNNER_MAIL_VIEW_H_
#define RUNNER_MAIL_VIEW_H_

#include <flutter_linux/flutter_linux.h>

// Answers "mailmux/mail_view": draws the HTML of a message with the
// system's WebKitGTK and returns the picture and where its links are.
void mail_view_register(FlBinaryMessenger* messenger);

#endif  // RUNNER_MAIL_VIEW_H_
