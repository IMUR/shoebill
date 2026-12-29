// SPDX-License-Identifier: MIT
// Development-only USB serial setup and direct AUDIO-frame TCP streaming.
// Entire module is excluded from CONFIG_BIRDCALL_RELEASE builds.
#pragma once

namespace birdcall::bench {
// Initializes Wi-Fi in RAM-only mode, starts the USB command task and runs the
// reconnecting bench stream loop. Never returns.
void start();
}  // namespace birdcall::bench
