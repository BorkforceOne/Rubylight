#include "../../main/jni/vulkan/between_cadence.h"
#include "../../main/jni/vulkan/frame_pacer.cpp"

#include <cassert>
#include <cstdio>
#include <deque>
#include <vector>

// How many frames fill a picture's refreshes, which one each refresh shows, and when the renderer
// starts and stops making them.

using namespace vkr;

namespace {

constexpr int64_t k60 = 16'666'667;
constexpr int64_t k120 = 8'333'333;
constexpr int64_t kMs = 1'000'000;

std::vector<int> shown(int refreshes, int frames) {
    std::vector<int> out;
    for (int step = 1; step <= refreshes; step++) out.push_back(betweenFrameAt(step, refreshes, frames));
    return out;
}

void framesPerPicture() {
    assert(betweenFrames(1, k120, 0, 5) == 1);   // The stream already fills the screen
    assert(betweenFrames(2, k120, 0, 5) == 2);   // 60 fps on 120 Hz
    assert(betweenFrames(4, k120, 0, 5) == 4);   // 30 fps
    assert(betweenFrames(5, k120, 0, 5) == 5);   // 24 fps
    assert(betweenFrames(6, k120, 0, 5) == 3);   // 5 of 6 would be uneven
    assert(betweenFrames(2, k120, 60, 5) == 1);  // A target the stream already reaches
    assert(betweenFrames(4, k120, 60, 5) == 2);  // 30 to 60
    assert(betweenFrames(2, k120, 240, 5) == 2); // More than the screen shows
    assert(betweenFrames(5, k120, 72, 5) == 3);  // 24 to 72 on 120 Hz: no even way
    assert(betweenFrames(0, k120, 0, 5) == 1);
}

void framesOverRefreshes() {
    assert((shown(1, 1) == std::vector<int> {1}));
    assert((shown(2, 2) == std::vector<int> {1, 2}));
    assert((shown(4, 2) == std::vector<int> {1, 1, 2, 2}));
    assert((shown(5, 3) == std::vector<int> {1, 2, 2, 3, 3}));
    // Every frame gets a turn, in order, and the picture itself comes last
    for (int refreshes = 1; refreshes <= 12; refreshes++) {
        for (int frames = 1; frames <= refreshes; frames++) {
            const std::vector<int> turns = shown(refreshes, frames);
            assert(turns.front() == 1 && turns.back() == frames);
            for (size_t i = 1; i < turns.size(); i++) assert(turns[i] - turns[i - 1] == 0 || turns[i] - turns[i - 1] == 1);
        }
    }
}

void motionScale() {
    BetweenChoice choice;
    assert(std::fabs(betweenMotionScale(choice, 1920, 1080) - 0.5f) < 0.001f);
    assert(std::fabs(betweenMotionScale(choice, 1280, 720) - 0.75f) < 0.001f);
    assert(betweenMotionScale(choice, 640, 360) == 1.0f);
    choice.generation = 4;
    assert(std::fabs(betweenMotionScale(choice, 1920, 1080) - 0.35f) < 0.001f);
    assert(betweenMotionScale(choice, 7680, 4320) == 0.25f);
    choice.motionPercent = 75;
    assert(betweenMotionScale(choice, 1920, 1080) == 0.75f);
    choice.motionPercent = 5;
    assert(betweenMotionScale(choice, 1920, 1080) == 0.25f);
}

void cadence() {
    BetweenCadence c;
    int64_t pts = 1000 * kMs;
    assert(c.onPicture(pts, k120) == 1 && c.inARow() == 0);
    for (int i = 1; i <= 9; i++) assert(c.onPicture(pts += k60, k120) == 2 && c.inARow() == i);
    // A lost picture: twice the gap, the same turn
    assert(c.onPicture(pts += 2 * k60, k120) == 2);
    assert(c.picturesInLastGap() == 2.0 && c.usualGapNs() == k60);
    assert(c.onPicture(pts += k60, k120) == 2 && c.picturesInLastGap() == 1.0);
    // A pause, and time going backwards, start over
    assert(c.onPicture(pts += 500 * kMs, k120) == 1 && c.inARow() == 0);
    assert(c.onPicture(pts += k60, k120) == 2 && c.inARow() == 1);
    assert(c.onPicture(pts - k60, k120) == 1 && c.inARow() == 0);
    c.reset();
    assert(c.onPicture(pts, 0) == 1 && c.inARow() == 0);
}

// Pictures at `fps`, up to `jitterMs` early or late, through the pacing they are shown with: the share of them
// that stays up for as many refreshes as turn() said, so is shown itself and not only the frames before it.
double shownThemselves(double fps, double hz, double jitterMs) {
    const int64_t period = static_cast<int64_t>(1e9 / hz), gap = static_cast<int64_t>(1e9 / fps);
    FramePacer pacer(PacingMode::Balanced, static_cast<int>(fps), period, JitterBuffer::Balanced);
    BetweenCadence c;
    std::deque<FrameTiming> waiting;
    const int64_t start = 1000 * kMs;
    int64_t next = start;
    uint32_t seed = 1;
    int pictures = 0, themselves = 0, turn = 1, step = 1;
    for (int64_t vsync = start; vsync < start + 20'000 * kMs; vsync += period) {
        for (;;) {
            FrameTiming timing;
            timing.hostPtsNs = next;
            timing.arrivalNs = next + 4 * kMs +
                    static_cast<int64_t>((static_cast<int>((seed >> 8) % 2001) - 1000) * 1e3 * jitterMs);
            if (timing.arrivalNs > vsync) break;
            seed = seed * 1664525u + 1013904223u;
            next += gap;
            pacer.onFrameArrived(timing);
            waiting.push_back(timing);
            if (waiting.size() > pacer.maxQueued()) waiting.pop_front();
        }
        const std::vector<FrameTiming> frames(waiting.begin(), waiting.end());
        const int choice = pacer.onVsync(vsync, frames.data(), frames.size());
        if (choice < 0) {
            step++;
            continue;
        }
        if (vsync > start + 2000 * kMs) {
            pictures++;
            if (step >= turn) themselves++;
        }
        c.onPicture(frames[static_cast<size_t>(choice)].hostPtsNs, period);
        turn = c.turn(vsync);
        step = 1;
        waiting.erase(waiting.begin(), waiting.begin() + choice + 1);
    }
    assert(pictures > 0);
    return static_cast<double>(themselves) / pictures;
}

void turns() {
    // Given the usual number each time, a third of the pictures would not be shown themselves at 60 on 100 Hz
    assert(shownThemselves(60, 100, 0) > 0.99);
    assert(shownThemselves(60, 100, 1.5) > 0.94);
    assert(shownThemselves(60, 90, 1) > 0.94);
    assert(shownThemselves(90, 144, 1) > 0.93);
    assert(shownThemselves(60, 144, 1) > 0.93);
    assert(shownThemselves(60, 165, 1) > 0.93);
    // What goes evenly into the screen's rate, or almost
    assert(shownThemselves(60, 118.76, 1) > 0.93);
    assert(shownThemselves(30, 118.76, 1) > 0.93);
    assert(shownThemselves(24, 144, 1) > 0.99);
    BetweenCadence c;
    c.onPicture(1000 * kMs, k120);
    assert(c.turn(1010 * kMs) == 1);
    c.onPicture(1000 * kMs + k60, k120);
    assert(c.turn(1010 * kMs + k60) == 2);
}

// Feeds pictures `gap` apart for `ns`; returns when the answer first changed, or -1
int64_t feed(BetweenDemand& d, int64_t& t, int64_t gap, int64_t ns) {
    const bool before = d.wanted();
    const int64_t start = t;
    int64_t changed = -1;
    while (t - start < ns) {
        t += gap;
        if (d.onPicture(t, t, k120, 0, 5) != before && changed < 0) changed = t - start;
    }
    return changed;
}

void demand() {
    BetweenDemand d;
    int64_t t = 1000 * kMs;
    assert(!d.settled());
    assert(feed(d, t, k120, 900 * kMs) == -1 && !d.settled());
    assert(feed(d, t, k120, 200 * kMs) == -1 && d.settled());
    d.reset();
    assert(!d.settled());
    const int64_t on = feed(d, t, k60, 2000 * kMs);
    assert(on >= BetweenDemand::kOnAfterNs && on < 700 * kMs && d.wanted());
    // The game reaching the screen's rate for a moment changes nothing
    assert(feed(d, t, k120, 1500 * kMs) == -1);
    assert(feed(d, t, k60, 500 * kMs) == -1);
    const int64_t off = feed(d, t, k120, 5000 * kMs);
    assert(off >= BetweenDemand::kOffAfterNs && off < 3300 * kMs && !d.wanted());
    assert(feed(d, t, k60, 2000 * kMs) > 0);
    t += 5000 * kMs;  // A pause
    d.onPicture(t, t, k120, 0, 5);
    assert(d.wanted());
    d.reset();
    assert(!d.wanted());
}

void delay() {
    BetweenDelay d;
    d.onHeld(27 * kMs, 8 * kMs);
    assert(d.take() == 8 * kMs);    // Nothing to compare with: the wait that was seen
    assert(d.take() == 8 * kMs);    // Nothing new
    d.restart();
    assert(d.take() == BetweenDelay::kUnknown);
    for (int i = 0; i < 15; i++) d.onAlone(80 * kMs);  // The stream's start
    for (int i = 0; i < 12; i++) d.onAlone(10 * kMs);
    for (int i = 0; i < 60; i++) d.onHeld(27 * kMs, 8 * kMs);
    assert(d.take() == 17 * kMs);
    for (int i = 0; i < 60; i++) d.onHeld(31 * kMs, 8 * kMs);
    assert(d.take() == 19 * kMs);   // With the second before
    assert(d.take() == 21 * kMs);
    d.restart();
    d.onHeld(12 * kMs, 8 * kMs);
    assert(d.take() == 8 * kMs);    // Never less than that wait
    d.onHeld(-5 * kMs, 8 * kMs);
    d.onHeld(1'500 * kMs, 8 * kMs);
    assert(d.take() == 8 * kMs);    // Times that cannot be
    for (int i = 0; i < 18; i++) d.onAlone(14 * kMs);  // Turned off for a moment, and slower
    d.restart();
    d.onHeld(30 * kMs, 8 * kMs);
    const int64_t alone = (12 * 10 + 18 * 14) * kMs / 30;
    assert(d.take() == 30 * kMs - alone);
}

}  // namespace

int main() {
    framesPerPicture();
    framesOverRefreshes();
    motionScale();
    cadence();
    turns();
    demand();
    delay();
    puts("vulkan_between_cadence_test: ok");
    return 0;
}
