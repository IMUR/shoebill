// SPDX-License-Identifier: MIT
// Small self-contained FIPS 180-4 SHA-256 and RFC 2104 HMAC-SHA-256.
// Pure C++ with no ESP-IDF or OS dependencies, safe with -fno-exceptions.
#pragma once

#include <stddef.h>
#include <stdint.h>

namespace birdcall {

void sha256(const uint8_t* data, size_t len, uint8_t out[32]);
void hmac_sha256(const uint8_t* key, size_t key_len,
                 const uint8_t* msg, size_t msg_len, uint8_t out[32]);

}  // namespace birdcall
