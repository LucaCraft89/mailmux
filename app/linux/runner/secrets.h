#ifndef RUNNER_SECRETS_H_
#define RUNNER_SECRETS_H_

#include <flutter_linux/flutter_linux.h>

// Answers "mailmux/secrets": read, write and delete in the desktop's
// keyring. flutter_secure_storage ends the whole app when there is none.
void secrets_register(FlBinaryMessenger* messenger);

#endif  // RUNNER_SECRETS_H_
