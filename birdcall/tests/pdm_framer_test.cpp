// SPDX-License-Identifier: MIT
// Tests PdmCapture.h framing/stride-rate logic and exact PCM gain scaling.
#include "PdmCapture.h"
#include "pcm_scale.h"

#include <cmath>
#include <cstdio>
#include <cstring>

static int failures = 0;
static void check(bool ok, const char* what) {
    std::printf("%s %s\n", ok ? "PASS" : "FAIL", what);
    if (!ok) failures++;
}

int main() {
    // WordFramer: split byte reads at odd byte boundaries + pair splits
    pdmsw::WordFramer fr;
    fr.stride = 2;
    uint8_t bytes[] = {0x10, 0x00, 0x10, 0x00, 0x20, 0x00, 0x20, 0x00, 0x30, 0x00, 0x30, 0x00};
    // Feed byte-by-byte so every read is 1 byte (odd byte count: tests hasByte retention)
    uint16_t collected[16]; size_t total = 0;
    uint16_t tmp[16];
    for (size_t i = 0; i < sizeof(bytes); i++) {
        size_t w = fr.unpack(&bytes[i], 1, tmp);
        size_t c = fr.compact(tmp, w);
        for (size_t j = 0; j < c; j++) collected[total++] = tmp[j];
    }
    check(total == 3 && collected[0] == 0x0010 && collected[1] == 0x0020 && collected[2] == 0x0030,
          "WordFramer byte phase + pair compaction exact under 1-byte reads");

    // Reset secondOfPair on stride change per caller contract, test stride 1 passthrough
    fr.stride = 1; fr.reset();
    fr.stride = 1;
    size_t w2 = fr.unpack(bytes, 4, tmp);
    size_t c2 = fr.compact(tmp, w2);
    check(c2 == 2 && tmp[0] == 0x0010 && tmp[1] == 0x0010, "stride 1 keeps all words");

    // WordRateDetector: initial settle window, then 400ms measurement; ignores windows with overruns
    pdmsw::WordRateDetector det;
    uint32_t expected = 48000 * pdmsw::kWordsPerSample;  // 192000 words/s plain
    uint64_t t = 1000000;
    // First call starts settle timer
    check(det.observe(0, t, expected, 0) == 0, "detector initial no decision");
    // During 100ms settle window
    t += 100000;
    det.observe(20000, t, expected, 0);
    // Measure 400ms at 384000 words/s -> ~153600 words (allow partial interval)
    t += 400000;
    uint8_t s = det.observe(153600, t, expected, 0);
    check(s == 2, "rate detector confirms stride 2 at ~384k words/s");
    check(det.observe(10, t + 400000, expected, 99) == 2, "once decided stride stays latched");

    // Overrun during measurement restarts measurement (never latches stride 1 from a lossy window)
    det.reset();
    t = 5000000;
    det.observe(0, t, expected, 0);
    t += 100000; det.observe(20000, t, expected, 0);
    t += 400000;
    check(det.observe(70000, t, expected, 1) == 0, "window with overrun never latches stride 1");

    // Exact PCM scaling equals BirdNETMic FixedAudio.h non-HPF formula at gain 24
    uint32_t gq20 = birdcall::gain_q8_to_q20(birdcall::kDefaultGainQ8);
    check(gq20 == 24u * (1u << 20), "gain 24 Q8 -> Q20 exact");
    const int32_t samples[] = {0, 65536, -65536, 1000000, -1000000, (1 << 30), -(1 << 30), (32767 * 65536), (-32768 * 65536)};
    bool exact = true;
    for (int32_t in : samples) {
        // Reference verbatim from FixedAudio.h non-HPF loop:
        int32_t x = in >> 16;
        const int64_t round = int64_t(1) << (20 - 1);
        int64_t a = ((int64_t)x * gq20 + round) >> 20;
        int16_t ref = a > 32767 ? 32767 : (a <= -32768 ? -32768 : int16_t(a));
        if (birdcall::filter_out_to_pcm16(in, gq20) != ref) exact = false;
    }
    check(exact, "PCM gain scaling matches BirdNETMic FixedAudio.h non-HPF bit for bit");

    std::printf(failures ? "%d FAILURE(S)\n" : "All PDM framing and PCM scaling checks passed\n", failures);
    return failures ? 1 : 0;
}
