// SPDX-License-Identifier: MIT
// Fixed digital gain applied to BirdNETMic PdmFilter output before narrowing
// to signed 16-bit PCM (BirdNETMic FW-14 / FixedAudio.h non-HPF path).
//
// PdmFilter outputs left-aligned int32 (int16 full scale << 16). BirdNETMic's
// non-HPF path computes:
//   x = in[i] >> 16
//   out[i] = clamp16(((int64_t)x * gain_q20 + (1 << 19)) >> 20)
// We pass gain from shoebill as Q8 fixed point (gain_q8, where gain 24 = 6144)
// and shift left by 12 to get exact Q20 without floating point on device.
#pragma once

#include <stdint.h>

namespace birdcall {

constexpr uint32_t kDefaultGainQ8 = 24u * 256u;  // BirdNETMic MicrophoneProfiles PDM gain = 24

inline uint32_t gain_q8_to_q20(uint16_t gain_q8) { return uint32_t(gain_q8) << 12; }

inline int16_t clamp_i16(int64_t a) {
    if (a > 32767) return 32767;
    if (a <= -32768) return -32768;
    return static_cast<int16_t>(a);
}

inline int16_t filter_out_to_pcm16(int32_t filter_out, uint32_t gain_q20) {
    int32_t x = filter_out >> 16;
    return clamp_i16(((static_cast<int64_t>(x) * gain_q20) + (int64_t)(1 << 19)) >> 20);
}

}  // namespace birdcall
