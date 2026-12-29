// SPDX-License-Identifier: MIT
// Birdcall link protocol v1 — portable, allocation-free frame and message codec.
// Shared by birdcall firmware and host tests. Shoebill's Rust side implements
// the same byte layout documented in birdcall/PROTOCOL.md.
#pragma once

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "sha256.h"

namespace birdcall {

constexpr uint16_t kProtocolVersion = 1;
constexpr size_t kHeaderSize = 4;          // type:u8, flags:u8, len:u16le
constexpr size_t kMaxPayload = 8192;       // larger lengths are protocol errors
constexpr size_t kMaxAudioSamples = 1024;  // ~21.3 ms at 48 kHz
constexpr size_t kSampleRate = 48000;
constexpr size_t kDeviceIdLen = 6;         // base MAC raw bytes
constexpr size_t kNonceLen = 16;
constexpr size_t kKeyLen = 32;
constexpr size_t kDigestLen = 32;
constexpr size_t kFwVerFieldLen = 32;      // NUL-padded UTF-8 semver in HELLO

// Frame types
enum FrameType : uint8_t {
    kFrameHello = 1,
    kFrameChallenge = 2,
    kFrameProof = 3,
    kFrameReady = 4,
    kFrameAudio = 5,
    kFrameStatus = 6,
    kFrameCommand = 7,
    kFrameData = 8,
    kFrameResult = 9,
    kFramePing = 10,
    kFramePong = 11,
};

// TLV tags (scoped per message type; see PROTOCOL.md)
namespace tag {
// READY
constexpr uint8_t kName = 1;
constexpr uint8_t kGainQ8 = 2;
// STATUS
constexpr uint8_t kRssiDbm = 1;
constexpr uint8_t kUptimeS = 2;
constexpr uint8_t kFreeHeap = 3;
constexpr uint8_t kOverruns = 4;
constexpr uint8_t kDroppedSamples = 5;
constexpr uint8_t kFwVersion = 6;
constexpr uint8_t kResetReason = 7;
constexpr uint8_t kBatteryMv = 8;  // 0xFFFF = on power / no battery
// COMMAND
constexpr uint8_t kCmd = 1;
constexpr uint8_t kDurationS = 2;
constexpr uint8_t kCmdName = 3;
constexpr uint8_t kCmdGainQ8 = 4;
constexpr uint8_t kSize = 5;
constexpr uint8_t kSha256 = 6;
constexpr uint8_t kVersion = 7;
// RESULT
constexpr uint8_t kResCmd = 1;
constexpr uint8_t kResStatus = 2;
constexpr uint8_t kNextOffset = 3;
constexpr uint8_t kProgressPermille = 4;
constexpr uint8_t kDetail = 5;
}  // namespace tag

// COMMAND opcodes
enum CommandOp : uint8_t {
    kCmdFind = 1,
    kCmdSetName = 2,
    kCmdSetGain = 3,
    kCmdRestart = 4,
    kCmdForget = 5,
    kCmdBeginUpdate = 6,
};

// RESULT status codes
enum ResultStatus : uint8_t {
    kResOk = 0,
    kResError = 1,
    kResProgress = 2,
    kResUnsupported = 3,
    kResReadyToReboot = 4,
};

struct FrameView {
    uint8_t type = 0;
    uint8_t flags = 0;
    const uint8_t* payload = nullptr;
    uint16_t len = 0;
};

// Incremental TCP byte-stream frame decoder. Accepts partial reads and multiple
// frames per feed. Drain with next() until kNeedMore BEFORE each feed() so the
// internal buffer (one max frame) always has room. Oversized frame length
// (> kMaxPayload) is a protocol error (caller must close connection); unknown
// types within kMaxPayload are framed intact by their length and returned to
// the caller, whose switch ignores unknown frame types without losing sync.
class FrameDecoder {
public:
    enum class Result { kFrame, kNeedMore, kError };

    Result next(FrameView& out) {
        if (pos_ == len_) {
            pos_ = len_ = 0;
        }
        // Compact consumed bytes before appending new data via feed() — here we
        // only scan existing buffer; feed() compacts before writing.
        size_t avail = len_ - pos_;
        if (avail < kHeaderSize) return Result::kNeedMore;
        const uint8_t* p = buf_ + pos_;
        uint16_t plen = uint16_t(p[2]) | (uint16_t(p[3]) << 8);
        if (plen > kMaxPayload) return Result::kError;
        if (avail < kHeaderSize + plen) return Result::kNeedMore;
        out.type = p[0];
        out.flags = p[1];
        out.len = plen;
        out.payload = p + kHeaderSize;
        pos_ += kHeaderSize + plen;
        return Result::kFrame;
    }

    // Append bytes to internal buffer (compacts consumed prefix first).
    bool feed(const uint8_t* data, size_t n) {
        if (pos_ > 0) {
            size_t rem = len_ - pos_;
            if (rem > 0) memmove(buf_, buf_ + pos_, rem);
            len_ = rem;
            pos_ = 0;
        }
        if (n > sizeof(buf_) - len_) return false;
        if (n > 0) memcpy(buf_ + len_, data, n);
        len_ += n;
        return true;
    }

private:
    static constexpr size_t kBufCap = kMaxPayload + kHeaderSize;
    uint8_t buf_[kBufCap];
    size_t pos_ = 0;
    size_t len_ = 0;
};

// Encodes a complete frame into out; returns total frame bytes (0 on overflow).
size_t encode_frame(uint8_t type, uint8_t flags, const uint8_t* payload, uint16_t len,
                    uint8_t* out, size_t cap);

// String / fixed-byte helpers
bool fixed_str_put(char dst[kFwVerFieldLen], const char* src);
size_t fixed_str_len(const char src[kFwVerFieldLen]);

// Handshake payloads and proofs
// HELLO (56 B): ver:u16le | device_id:6 | fw_ver:32 NUL-padded | nonce_c:16
bool build_hello(uint8_t out[56], const uint8_t device_id[6], const char* fw_ver,
                 const uint8_t nonce_c[16]);
bool parse_hello(const uint8_t* p, size_t len, uint16_t& ver, uint8_t device_id[6],
                 char fw_ver_out[kFwVerFieldLen + 1], uint8_t nonce_c[16]);
// CHALLENGE (50 B): ver:u16le | nonce_s:16 | server_proof:32
bool build_challenge(uint8_t out[50], const uint8_t nonce_s[16],
                     const uint8_t server_proof[32]);
bool parse_challenge(const uint8_t* p, size_t len, uint16_t& ver,
                     uint8_t nonce_s[16], uint8_t server_proof[32]);

void compute_server_proof(const uint8_t key[32], const uint8_t nonce_c[16],
                          const uint8_t nonce_s[16], const uint8_t device_id[6],
                          uint8_t out[32]);
void compute_birdcall_proof(const uint8_t key[32], const uint8_t nonce_c[16],
                            const uint8_t nonce_s[16], const uint8_t device_id[6],
                            uint8_t out[32]);
bool constant_time_eq(const uint8_t* a, const uint8_t* b, size_t n);

// AUDIO payload helpers
bool build_audio(uint8_t* out, size_t cap, uint32_t first_sample,
                 const int16_t* samples, uint16_t count, uint16_t& payload_len);
bool parse_audio(const uint8_t* p, uint16_t len, uint32_t& first_sample,
                 const uint8_t*& samples_le, uint16_t& count);
uint16_t encode_s16le_samples(const int16_t* in, uint8_t* out, uint16_t count);
void decode_s16le_samples(const uint8_t* in, int16_t* out, uint16_t count);

// DATA payload helpers (offset:u32le + firmware bytes)
bool build_data(uint8_t* out, size_t cap, uint32_t offset, const uint8_t* data,
                uint16_t n, uint16_t& payload_len);

// TLV writer over caller buffer (no heap)
class TlvWriter {
public:
    TlvWriter(uint8_t* buf, size_t cap) : buf_(buf), cap_(cap) {}
    bool ok() const { return ok_; }
    size_t size() const { return size_; }
    bool put(uint8_t tag, const void* value, uint16_t n);
    bool put_u8(uint8_t tag, uint8_t v);
    bool put_i8(uint8_t tag, int8_t v);
    bool put_u16(uint8_t tag, uint16_t v);
    bool put_u32(uint8_t tag, uint32_t v);
    bool put_bytes(uint8_t tag, const char* s, size_t max_len);

private:
    uint8_t* buf_;
    size_t cap_;
    size_t size_ = 0;
    bool ok_ = true;
};

// TLV reader; unknown tags are simply skipped by caller not matching them.
class TlvReader {
public:
    TlvReader(const uint8_t* buf, size_t len) : p_(buf), len_(len) {}
    bool next(uint8_t& tag, const uint8_t*& val, uint16_t& n);
    bool bad() const { return bad_; }

private:
    const uint8_t* p_;
    size_t len_;
    size_t pos_ = 0;
    bool bad_ = false;
};

inline uint16_t get_u16le(const uint8_t* p) { return uint16_t(p[0]) | (uint16_t(p[1]) << 8); }
inline uint32_t get_u32le(const uint8_t* p) {
    return uint32_t(p[0]) | (uint32_t(p[1]) << 8) | (uint32_t(p[2]) << 16) | (uint32_t(p[3]) << 24);
}
inline void put_u16le(uint8_t* p, uint16_t v) { p[0] = uint8_t(v); p[1] = uint8_t(v >> 8); }
inline void put_u32le(uint8_t* p, uint32_t v) {
    p[0] = uint8_t(v); p[1] = uint8_t(v >> 8); p[2] = uint8_t(v >> 16); p[3] = uint8_t(v >> 24);
}

}  // namespace birdcall
