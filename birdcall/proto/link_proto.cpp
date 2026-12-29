// SPDX-License-Identifier: MIT
#include "link_proto.h"

#include <string.h>

namespace birdcall {

size_t encode_frame(uint8_t type, uint8_t flags, const uint8_t* payload, uint16_t len,
                    uint8_t* out, size_t cap) {
    if (len > kMaxPayload || cap < kHeaderSize + len) return 0;
    out[0] = type;
    out[1] = flags;
    put_u16le(out + 2, len);
    if (len > 0 && payload) memcpy(out + kHeaderSize, payload, len);
    return kHeaderSize + len;
}

bool fixed_str_put(char dst[kFwVerFieldLen], const char* src) {
    memset(dst, 0, kFwVerFieldLen);
    if (!src) return false;
    size_t n = strlen(src);
    if (n >= kFwVerFieldLen) return false;  // max 31 bytes + NUL terminator
    memcpy(dst, src, n);
    return true;
}

size_t fixed_str_len(const char src[kFwVerFieldLen]) {
    size_t n = 0;
    while (n < kFwVerFieldLen && src[n] != '\0') n++;
    return n;
}

bool build_hello(uint8_t out[56], const uint8_t device_id[6], const char* fw_ver,
                 const uint8_t nonce_c[16]) {
    memset(out, 0, 56);
    put_u16le(out, kProtocolVersion);
    memcpy(out + 2, device_id, 6);
    char field[kFwVerFieldLen];
    if (!fixed_str_put(field, fw_ver)) return false;
    memcpy(out + 8, field, kFwVerFieldLen);
    memcpy(out + 40, nonce_c, 16);
    return true;
}

bool parse_hello(const uint8_t* p, size_t len, uint16_t& ver, uint8_t device_id[6],
                 char fw_ver_out[kFwVerFieldLen + 1], uint8_t nonce_c[16]) {
    if (len != 56) return false;
    ver = get_u16le(p);
    memcpy(device_id, p + 2, 6);
    memcpy(fw_ver_out, p + 8, kFwVerFieldLen);
    fw_ver_out[kFwVerFieldLen] = '\0';
    memcpy(nonce_c, p + 40, 16);
    return true;
}

bool build_challenge(uint8_t out[50], const uint8_t nonce_s[16],
                     const uint8_t server_proof[32]) {
    put_u16le(out, kProtocolVersion);
    memcpy(out + 2, nonce_s, 16);
    memcpy(out + 18, server_proof, 32);
    return true;
}

bool parse_challenge(const uint8_t* p, size_t len, uint16_t& ver,
                     uint8_t nonce_s[16], uint8_t server_proof[32]) {
    if (len != 50) return false;
    ver = get_u16le(p);
    memcpy(nonce_s, p + 2, 16);
    memcpy(server_proof, p + 18, 32);
    return true;
}

void compute_server_proof(const uint8_t key[32], const uint8_t nonce_c[16],
                          const uint8_t nonce_s[16], const uint8_t device_id[6],
                          uint8_t out[32]) {
    uint8_t msg[47];
    memcpy(msg, "shoebill", 8);
    msg[8] = 0x00;
    memcpy(msg + 9, nonce_c, 16);
    memcpy(msg + 25, nonce_s, 16);
    memcpy(msg + 41, device_id, 6);
    hmac_sha256(key, kKeyLen, msg, sizeof(msg), out);
}

void compute_birdcall_proof(const uint8_t key[32], const uint8_t nonce_c[16],
                            const uint8_t nonce_s[16], const uint8_t device_id[6],
                            uint8_t out[32]) {
    uint8_t msg[47];
    memcpy(msg, "birdcall", 8);
    msg[8] = 0x00;
    memcpy(msg + 9, nonce_s, 16);
    memcpy(msg + 25, nonce_c, 16);
    memcpy(msg + 41, device_id, 6);
    hmac_sha256(key, kKeyLen, msg, sizeof(msg), out);
}

bool constant_time_eq(const uint8_t* a, const uint8_t* b, size_t n) {
    uint8_t diff = 0;
    for (size_t i = 0; i < n; i++) diff |= uint8_t(a[i] ^ b[i]);
    return diff == 0;
}

uint16_t encode_s16le_samples(const int16_t* in, uint8_t* out, uint16_t count) {
    for (uint16_t i = 0; i < count; i++) put_u16le(out + 2 * i, uint16_t(in[i]));
    return uint16_t(2 * count);
}

void decode_s16le_samples(const uint8_t* in, int16_t* out, uint16_t count) {
    for (uint16_t i = 0; i < count; i++) out[i] = int16_t(get_u16le(in + 2 * i));
}

bool build_audio(uint8_t* out, size_t cap, uint32_t first_sample,
                 const int16_t* samples, uint16_t count, uint16_t& payload_len) {
    if (count == 0 || count > kMaxAudioSamples) return false;
    size_t total = 4 + size_t(count) * 2;
    if (cap < total) return false;
    put_u32le(out, first_sample);
    encode_s16le_samples(samples, out + 4, count);
    payload_len = uint16_t(total);
    return true;
}

bool parse_audio(const uint8_t* p, uint16_t len, uint32_t& first_sample,
                 const uint8_t*& samples_le, uint16_t& count) {
    if (len < 6 || ((len - 4) % 2) != 0) return false;
    count = uint16_t((len - 4) / 2);
    if (count > kMaxAudioSamples) return false;
    first_sample = get_u32le(p);
    samples_le = p + 4;  // little-endian bytes: decode with decode_s16le_samples (alignment-safe)
    return true;
}

bool build_data(uint8_t* out, size_t cap, uint32_t offset, const uint8_t* data,
                uint16_t n, uint16_t& payload_len) {
    size_t total = 4 + size_t(n);
    if (cap < total || total > kMaxPayload) return false;
    put_u32le(out, offset);
    if (n > 0) memcpy(out + 4, data, n);
    payload_len = uint16_t(total);
    return true;
}

bool TlvWriter::put(uint8_t t, const void* value, uint16_t n) {
    if (!ok_) return false;
    if (size_ + 3 + n > cap_) { ok_ = false; return false; }
    buf_[size_] = t;
    put_u16le(buf_ + size_ + 1, n);
    if (n > 0 && value) memcpy(buf_ + size_ + 3, value, n);
    size_ += 3 + n;
    return true;
}

bool TlvWriter::put_u8(uint8_t t, uint8_t v) { return put(t, &v, 1); }
bool TlvWriter::put_i8(uint8_t t, int8_t v) { return put(t, &v, 1); }
bool TlvWriter::put_u16(uint8_t t, uint16_t v) {
    uint8_t b[2]; put_u16le(b, v);
    return put(t, b, 2);
}
bool TlvWriter::put_u32(uint8_t t, uint32_t v) {
    uint8_t b[4]; put_u32le(b, v);
    return put(t, b, 4);
}
bool TlvWriter::put_bytes(uint8_t t, const char* s, size_t max_len) {
    size_t n = s ? strlen(s) : 0;
    if (n > max_len || n > 0xFFFF) { ok_ = false; return false; }
    return put(t, s, uint16_t(n));
}

bool TlvReader::next(uint8_t& tag_out, const uint8_t*& val, uint16_t& n) {
    if (pos_ >= len_) return false;
    if (len_ - pos_ < 3) { bad_ = true; return false; }
    tag_out = p_[pos_];
    n = get_u16le(p_ + pos_ + 1);
    if (size_t(n) > len_ - pos_ - 3) { bad_ = true; return false; }
    val = p_ + pos_ + 3;
    pos_ += 3 + n;
    return true;
}

}  // namespace birdcall
