// Only a fresh, single-finger contact can arm Back. A second finger disarms
// the whole gesture, even if it lifts before the finger on the edge.
#pragma once

#include <math.h>
#include <stdbool.h>

static inline bool nj_edge_single(bool armed, bool began, unsigned fingers) {
    if (fingers > 1) return false;
    return began ? fingers == 1 : armed;
}

static inline bool nj_edge_back(bool armed, double width, double distance, double dy, double speed) {
    return armed && distance > fabs(dy) &&
        (distance >= fmin(68, width * 0.2) || (distance >= 12 && speed > 450));
}
