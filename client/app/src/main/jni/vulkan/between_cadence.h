#pragma once
// How many refreshes each picture of the stream gets, how many different frames fill them
// (lsfg/InBetween.h makes the ones in between), and whether the stream leaves any to fill.
// Plain arithmetic, tested on the host (vulkan_between_cadence_test.cpp).
// Written 2026-12-24 for RamazanKara/Rubylight.

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vkr {

// The user's choice, as VulkanRenderer::setBetween() takes it
struct BetweenChoice {
    static constexpr int kMotionAutomatic = 0;
    static constexpr int kTargetScreen = 0;

    bool enabled = false;
    int generation = 3;                     // 3 for LSFG 3.1, 4 for LSFG 4
    int motionPercent = kMotionAutomatic;   // The size motion is measured at, 25 to 100 % of the picture's
    int targetFps = kTargetScreen;          // Frames a second to reach, or as many as the screen shows

    bool operator==(const BetweenChoice& o) const {
        return enabled == o.enabled && generation == o.generation && motionPercent == o.motionPercent &&
                targetFps == o.targetFps;
    }
};

// The size motion is measured at when the user leaves it to us. What it costs goes by its area, so
// the automatic one is a size rather than a share of the picture. LSFG 4 does several times the work
// of 3.1 a pixel, and the GPU runs no faster than it has to: on an AYN Thor (Adreno 740) 1080p at 35 %
// keeps it 75 % busy at 60 fps, and at 100 % it shows 12 of the 60 pictures.
inline float betweenMotionScale(const BetweenChoice& choice, uint32_t width, uint32_t height) {
    if (choice.motionPercent > 0) {
        return std::clamp(static_cast<float>(choice.motionPercent) / 100.0f, 0.25f, 1.0f);
    }
    const double area = std::max(1.0, static_cast<double>(width) * height);
    const double wanted = choice.generation == 4 ? 672.0 * 378.0 : 960.0 * 540.0;
    return static_cast<float>(std::clamp(std::sqrt(wanted / area), 0.25, 1.0));
}

// How many different frames a picture that stays `refreshes` refreshes gets, the picture itself among
// them, for targetFps frames a second. An even share of the refreshes goes before a higher count:
// 3 frames over 4 refreshes would show one of them twice as long as the others.
inline int betweenFrames(int refreshes, int64_t periodNs, int targetFps, int maxFrames) {
    int most = std::min(refreshes, maxFrames);
    if (targetFps > 0 && periodNs > 0) {
        const double wanted = static_cast<double>(targetFps) * static_cast<double>(refreshes) *
                static_cast<double>(periodNs) / 1e9;
        most = std::clamp(static_cast<int>(wanted + 0.5), 1, std::max(most, 1));
    }
    for (int frames = most; frames > 1; frames--) {
        if (refreshes % frames == 0) {
            return frames;
        }
    }
    return std::max(most, 1);  // Nothing divides it (24 fps on 120 Hz with a target of 60): spread out
}

// Which of its `frames` a picture shows at refresh `step` of `refreshes`, both counted from 1. The
// last is the picture itself.
inline int betweenFrameAt(int step, int refreshes, int frames) {
    return (step * frames + refreshes - 1) / refreshes;
}

class BetweenCadence {
public:
    // Pictures further apart than this are not one movement (a pause, a loading screen, a stall)
    static constexpr int64_t kLongestGapNs = 100'000'000;

    // A picture stamped ptsNs is about to be shown on a screen that refreshes every periodNs.
    // Returns how many refreshes it gets, at least 1.
    int onPicture(int64_t ptsNs, int64_t periodNs) {
        const int64_t gapNs = ptsNs - lastPtsNs_;
        const bool first = lastPtsNs_ == 0;
        lastPtsNs_ = ptsNs;
        if (first || gapNs <= 0 || gapNs > kLongestGapNs || periodNs <= 0) {
            restart();
            return 1;
        }
        inARow_++;
        lastGapNs_ = gapNs;
        gaps_[next_] = gapNs;
        next_ = (next_ + 1) % gaps_.size();
        count_ = std::min(count_ + 1, gaps_.size());
        // The median: one lost picture doubles a gap, but the next one still comes at the usual time
        std::array<int64_t, kGaps> sorted = gaps_;
        std::sort(sorted.begin(), sorted.begin() + static_cast<std::ptrdiff_t>(count_));
        usualNs_ = sorted[count_ / 2];
        periodNs_ = periodNs;
        return static_cast<int>(std::max<int64_t>((usualNs_ + periodNs / 2) / periodNs, 1));
    }

    // The picture onPicture() was just told of goes up at the vsync at vsyncNs: how many refreshes it has
    // until the next one does. Where the stream's rate goes evenly into the screen's that is the usual
    // number. Elsewhere the pictures take turns (60 fps on 100 Hz: 2, 2, 1), and one that has fewer than
    // it was given frames for would be replaced before it was shown itself.
    int turn(int64_t vsyncNs) {
        const int64_t delayNs = vsyncNs - lastPtsNs_;
        delays_[next_] = delayNs;
        if (inARow_ == 0 || periodNs_ <= 0) {
            return 1;
        }
        const double usual = static_cast<double>(usualNs_) / static_cast<double>(periodNs_);
        const int even = std::max(static_cast<int>(usual + 0.5), 1);
        if (std::abs(usual - even) < kEvenWithin) {
            return even;
        }
        // The least any of the last few waited is what each has to; the next goes up at the first vsync after that
        int64_t leastNs = delayNs;
        for (size_t back = 1; back <= std::min(count_, kGaps - 1); back++) {
            leastNs = std::min(leastNs, delays_[(next_ + delays_.size() - back) % delays_.size()]);
        }
        const double untilNext = static_cast<double>(usualNs_ - (delayNs - leastNs)) / static_cast<double>(periodNs_);
        return std::clamp(static_cast<int>(std::ceil(untilNext - kJitter)), 1, even + 1);
    }

    // Pictures since the last break, not counting the one after it
    int inARow() const { return inARow_; }
    // The usual time between two pictures, 0 before there is one
    int64_t usualGapNs() const { return usualNs_; }
    // How many pictures the stream had in the last gap: more than 1 if some never got here
    double picturesInLastGap() const {
        return usualNs_ > 0 ? std::max(1.0, std::round(static_cast<double>(lastGapNs_) / static_cast<double>(usualNs_))) : 0.0;
    }

    void reset() {
        lastPtsNs_ = 0;
        restart();
    }

private:
    static constexpr size_t kGaps = 9;
    // In refreshes: how far from a whole number a picture's turn still counts as one, and how far
    // timestamps may be off
    static constexpr double kEvenWithin = 0.1;
    static constexpr double kJitter = 0.15;

    void restart() {
        inARow_ = 0;
        count_ = 0;
        next_ = 0;
        usualNs_ = 0;
    }

    int64_t lastPtsNs_ = 0;
    int64_t usualNs_ = 0;
    int64_t lastGapNs_ = 0;
    int64_t periodNs_ = 0;
    std::array<int64_t, kGaps> gaps_ {};
    std::array<int64_t, kGaps> delays_ {};  // From timestamp to vsync, that of the latest picture at next_
    size_t count_ = 0;
    size_t next_ = 0;
    int inARow_ = 0;
};

// Whether the stream leaves refreshes to fill, settled so that a game hovering around the screen's
// rate does not switch the renderer's pacing back and forth. Pictures that stop coming change nothing.
class BetweenDemand {
public:
    static constexpr int64_t kOnAfterNs = 500'000'000;
    static constexpr int64_t kOffAfterNs = 3'000'000'000;

    // For each picture as it is decoded, with what betweenFrames() takes. Returns whether frames in
    // between are wanted.
    bool onPicture(int64_t ptsNs, int64_t nowNs, int64_t periodNs, int targetFps, int maxFrames) {
        const int refreshes = cadence_.onPicture(ptsNs, periodNs);
        if (startedNs_ == 0) {
            startedNs_ = nowNs;
        }
        settled_ = settled_ || nowNs - startedNs_ > 2 * kOnAfterNs;
        if (cadence_.inARow() == 0) {
            sinceNs_ = 0;
            return wanted_;
        }
        if ((betweenFrames(refreshes, periodNs, targetFps, maxFrames) >= 2) == wanted_) {
            sinceNs_ = 0;
        }
        else if (sinceNs_ == 0) {
            sinceNs_ = nowNs;
        }
        else if (nowNs - sinceNs_ >= (wanted_ ? kOffAfterNs : kOnAfterNs)) {
            wanted_ = !wanted_;
            sinceNs_ = 0;
        }
        return wanted_;
    }

    bool wanted() const { return wanted_; }
    // Whether it has seen enough of the stream to say no
    bool settled() const { return settled_; }
    void reset() { *this = BetweenDemand {}; }

private:
    BetweenCadence cadence_;
    bool wanted_ = false;
    bool settled_ = false;
    int64_t sinceNs_ = 0;
    int64_t startedNs_ = 0;
};

// How much later a picture reaches the screen for the frames made before it: against how long the
// stream's pictures took while there were none, so whatever the frames change is in it (the refreshes
// they are shown for, the GPU's time for them, another pacing). The caller says from when a picture's
// time to the screen counts, the same with and without them.
class BetweenDelay {
public:
    static constexpr int64_t kUnknown = -1;

    // A picture without any, shown toScreenNs after its time began
    void onAlone(int64_t toScreenNs) {
        if (skipped_ < kSettling) {
            skipped_++;
            return;
        }
        alone_.add(toScreenNs, 0);
        if (alone_.count == kWindow) {
            const int64_t now = alone_.average();
            aloneNs_ = aloneNs_ == kUnknown ? now : (aloneNs_ + now) / 2;
            alone_ = {};
        }
    }

    // One that waited heldNs on the frames before it, from the refresh it would have gone up at
    void onHeld(int64_t toScreenNs, int64_t heldNs) { held_.add(toScreenNs, heldNs); }

    // The average since the last call and the one before it, or kUnknown
    int64_t take() {
        if (held_.count == 0) {
            return lastNs_;
        }
        const int64_t alone = aloneNs_ != kUnknown ? aloneNs_ : alone_.count >= kFew ? alone_.average() : kUnknown;
        const int64_t held = held_.heldNs / held_.count;
        // Never less than the wait that was seen: the network's own unevenness is in the rest
        const int64_t now = alone == kUnknown ? held : std::max(held, held_.average() - alone);
        const int64_t shown = lastNs_ == kUnknown ? now : (lastNs_ + now) / 2;
        lastNs_ = now;
        held_ = {};
        return shown;
    }

    // Other frames from here on. What the stream took without any stays known.
    void restart() {
        held_ = {};
        lastNs_ = kUnknown;
    }

private:
    static constexpr int kWindow = 30;
    static constexpr int kFew = 10;
    static constexpr int kSettling = 15;  // A stream's first pictures take longer than all others
    struct Span {
        int64_t toScreenNs = 0;
        int64_t heldNs = 0;
        int count = 0;
        void add(int64_t toScreen, int64_t held) {
            // Outside a second, the frame's timing must be wrong
            if (toScreen < 0 || toScreen >= 1'000'000'000) {
                return;
            }
            toScreenNs += toScreen;
            heldNs += held;
            count++;
        }
        int64_t average() const { return toScreenNs / count; }
    };
    Span alone_;
    Span held_;
    int skipped_ = 0;
    int64_t aloneNs_ = kUnknown;
    int64_t lastNs_ = kUnknown;
};

}  // namespace vkr
