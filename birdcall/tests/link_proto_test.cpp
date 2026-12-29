// SPDX-License-Identifier: MIT
// Desktop tests for pure protocol codec and SHA-256/HMAC-SHA-256.
// Build via `make birdcall-test`.
#include "proto/link_proto.h"
#include "proto/sha256.h"
#include "pcm_scale.h"

#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

static int failures = 0;
static void check(bool ok, const char* what) {
    std::printf("%s %s\n", ok ? "PASS" : "FAIL", what);
    if (!ok) failures++;
}

static std::vector<uint8_t> hex(const char* s) {
    std::vector<uint8_t> out;
    auto nib = [](char c) -> int {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return 0;
    };
    for (size_t i = 0; s[i] && s[i + 1]; i += 2) out.push_back(uint8_t(nib(s[i]) * 16 + nib(s[i + 1])));
    return out;
}

static bool eq_hex(const uint8_t* got, const char* want_hex) {
    auto w = hex(want_hex);
    return memcmp(got, w.data(), w.size()) == 0;
}

int main() {
    // FIPS 180-4 SHA-256 vectors
    uint8_t d[32];
    birdcall::sha256(reinterpret_cast<const uint8_t*>(""), 0, d);
    check(eq_hex(d, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), "SHA-256 empty string");
    birdcall::sha256(reinterpret_cast<const uint8_t*>("abc"), 3, d);
    check(eq_hex(d, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"), "SHA-256 abc");
    std::string long_s(1000000, 'a');
    birdcall::sha256(reinterpret_cast<const uint8_t*>(long_s.data()), long_s.size(), d);
    check(eq_hex(d, "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"), "SHA-256 1,000,000 'a' streamed");

    // RFC 4231 HMAC-SHA-256 vectors
    uint8_t k1[20]; memset(k1, 0x0b, sizeof(k1));
    birdcall::hmac_sha256(k1, 20, reinterpret_cast<const uint8_t*>("Hi There"), 8, d);
    check(eq_hex(d, "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"), "HMAC RFC4231 TC1");
    birdcall::hmac_sha256(reinterpret_cast<const uint8_t*>("Jefe"), 4,
                          reinterpret_cast<const uint8_t*>("what do ya want for nothing?"), 28, d);
    check(eq_hex(d, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"), "HMAC RFC4231 TC2");
    uint8_t k131[131]; memset(k131, 0xaa, sizeof(k131));
    birdcall::hmac_sha256(k131, 131, reinterpret_cast<const uint8_t*>("Test Using Larger Than Block-Size Key - Hash Key First"), 54, d);
    check(eq_hex(d, "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"), "HMAC RFC4231 TC6 (>64B key)");

    // PROTOCOL.md independent Python-generated proof test vectors
    auto key = hex("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff");
    auto nc = hex("ffeeddccbbaa99887766554433221100");
    auto ns = hex("0123456789abcdeffedcba9876543210");
    auto dev = hex("44bd8dac9224");
    uint8_t sp[32], bp[32];
    birdcall::compute_server_proof(key.data(), nc.data(), ns.data(), dev.data(), sp);
    birdcall::compute_birdcall_proof(key.data(), nc.data(), ns.data(), dev.data(), bp);
    check(eq_hex(sp, "0f2fe9dfaf8339d3bf470b83567aa006bd7307da87e4db8841e7b05e8b38b5c3"), "server_proof matches Python hmac reference");
    check(eq_hex(bp, "e88fd6000e662a76bdf9d28b70286a6b1d3eb279f207134127a72750e71085bb"), "birdcall_proof matches Python hmac reference");
    check(birdcall::constant_time_eq(sp, sp, 32) && !birdcall::constant_time_eq(sp, bp, 32), "constant_time_eq basic");

    // HELLO / CHALLENGE byte layout round-trip
    uint8_t hello[56];
    check(birdcall::build_hello(hello, dev.data(), "0.1.0", nc.data()), "build_hello");
    uint16_t ver = 0; uint8_t dev2[6], nc2[16]; char fw[33];
    check(birdcall::parse_hello(hello, sizeof(hello), ver, dev2, fw, nc2), "parse_hello");
    check(ver == birdcall::kProtocolVersion && memcmp(dev2, dev.data(), 6) == 0 && strcmp(fw, "0.1.0") == 0 && memcmp(nc2, nc.data(), 16) == 0, "hello round-trip fields");
    check(!birdcall::build_hello(hello, dev.data(), "123456789012345678901234567890123", nc.data()), "hello rejects overlong version string");

    uint8_t chal[50];
    birdcall::build_challenge(chal, ns.data(), sp);
    uint8_t ns2[16], sp2[32];
    check(birdcall::parse_challenge(chal, 50, ver, ns2, sp2) && memcmp(sp2, sp, 32) == 0, "challenge round-trip");

    // Frame encode/decode: fragmented 1-byte-at-a-time TCP reads and batched reads
    int16_t pcm[300];
    for (int i = 0; i < 300; i++) pcm[i] = int16_t(i * 7 - 1000);
    uint8_t payload[2052]; uint16_t plen = 0;
    check(birdcall::build_audio(payload, sizeof(payload), 0xFFFFFF00u, pcm, 300, plen) && plen == 604, "audio frame payload length 4 + 2N");

    uint8_t f1[2100], f2[64];
    size_t n1 = birdcall::encode_frame(birdcall::kFrameAudio, 0, payload, plen, f1, sizeof(f1));
    uint8_t tlvbuf[64];
    birdcall::TlvWriter tw(tlvbuf, sizeof(tlvbuf));
    tw.put_u8(birdcall::tag::kResCmd, birdcall::kCmdFind);
    tw.put_u8(birdcall::tag::kResStatus, birdcall::kResOk);
    check(tw.ok(), "tlv writer ok");
    size_t n2 = birdcall::encode_frame(birdcall::kFrameResult, 0, tlvbuf, uint16_t(tw.size()), f2, sizeof(f2));
    check(n1 == 608 && n2 > 4, "frame lengths include 4-byte header");

    birdcall::FrameDecoder dec;
    std::vector<uint8_t> stream;
    for (size_t i = 0; i < n1; i++) stream.push_back(f1[i]);
    for (size_t i = 0; i < n2; i++) stream.push_back(f2[i]);
    // Even append an unknown frame type (id 200) within limit: decoder must skip it cleanly
    uint8_t f3[20]; size_t n3 = birdcall::encode_frame(200, 9, tlvbuf, 5, f3, sizeof(f3));
    for (size_t i = 0; i < n3; i++) stream.push_back(f3[i]);

    int frames_got = 0;
    bool fed_ok = true;
    birdcall::FrameView fv;
    for (size_t i = 0; i < stream.size(); i++) {
        if (!dec.feed(&stream[i], 1)) fed_ok = false;
        while (true) {
            auto r = dec.next(fv);
            if (r == birdcall::FrameDecoder::Result::kNeedMore) break;
            check(r == birdcall::FrameDecoder::Result::kFrame, "decoder frame status");
            if (r != birdcall::FrameDecoder::Result::kFrame) break;
            if (fv.type == birdcall::kFrameAudio) {
                uint32_t first = 0; const uint8_t* sle = nullptr; uint16_t cnt = 0;
                // Decode into aligned buffer to verify values
                check(birdcall::parse_audio(fv.payload, fv.len, first, sle, cnt) && first == 0xFFFFFF00u && cnt == 300, "audio parse fields");
                int16_t decbuf[300];
                birdcall::decode_s16le_samples(sle, decbuf, cnt);
                check(memcmp(decbuf, pcm, sizeof(pcm)) == 0, "audio samples exact after unaligned buffer placement");
            } else if (fv.type == birdcall::kFrameResult) {
                birdcall::TlvReader tr(fv.payload, fv.len);
                uint8_t t; const uint8_t* v; uint16_t n;
                int fields = 0;
                while (tr.next(t, v, n)) {
                    if (t == birdcall::tag::kResCmd) { check(n == 1 && v[0] == birdcall::kCmdFind, "tlv cmd field"); fields++; }
                    if (t == birdcall::tag::kResStatus) { check(n == 1 && v[0] == birdcall::kResOk, "tlv status field"); fields++; }
                }
                check(fields == 2 && !tr.bad(), "tlv round-trip complete");
            } else {
                check(fv.type == 200 && fv.flags == 9, "unknown frame type surfaced or skipped with intact length");
            }
            frames_got++;
        }
    }
    check(fed_ok, "all 1-byte fragment feeds accepted");
    check(frames_got == 3, "all three frames decoded (including unknown type) under 1-byte fragmentation");

    // Oversized payload length rejected
    uint8_t badhdr[4] = {5, 0, 0xFF, 0xFF};
    birdcall::FrameDecoder dec_bad;
    dec_bad.feed(badhdr, 4);
    check(dec_bad.next(fv) == birdcall::FrameDecoder::Result::kError, "oversized length rejected as protocol error");

    // u32 sample index wrap delta (modular arithmetic)
    uint32_t prev_next = 0xFFFFFFFEu, frame_first = 0x00000002u;
    int32_t delta = int32_t(frame_first - prev_next);  // 4 samples forward across wrap
    check(delta == 4, "uint32 wrap serial arithmetic yields +4 sample jump");

    // TLV malformed handling
    uint8_t trunc_tlv[4] = {1, 10, 0, 42};
    birdcall::TlvReader tr_bad(trunc_tlv, sizeof(trunc_tlv));
    uint8_t t; const uint8_t* v; uint16_t n;
    check(!tr_bad.next(t, v, n) && tr_bad.bad(), "truncated TLV detected without reading out of bounds");

    printf(failures ? "%d FAILURE(S)\n" : "All link protocol and SHA/HMAC checks passed\n", failures);
    return failures ? 1 : 0;
}
