// cc -std=c11 tests/ios_edge_swipe.c -lm -o /tmp/ios-edge && /tmp/ios-edge
#include "../src/ios_bridge/edge_swipe.h"
#include <assert.h>

int main(void) {
    // A long swipe or a short flick inward counts. Other directions do not.
    bool solo = nj_edge_single(false, true, 1);
    assert(!nj_edge_single(false, false, 1));
    assert(nj_edge_single(solo, false, 1));
    assert(nj_edge_back(solo, 390, 70, 5, 0));
    assert(nj_edge_back(solo, 390, 13, 3, 500));
    assert(!nj_edge_back(solo, 390, -80, 5, 600));
    assert(!nj_edge_back(solo, 390, 70, 90, 600));

    // Simultaneous fingers, a held finger then an edge touch, or a second tap mid-swipe.
    assert(!nj_edge_back(nj_edge_single(false, true, 2), 390, 80, 0, 0));
    bool interrupted = nj_edge_single(solo, true, 2);
    assert(!nj_edge_back(interrupted, 390, 80, 0, 0));
    assert(!nj_edge_single(interrupted, true, 3));
    interrupted = nj_edge_single(interrupted, false, 1);
    assert(!nj_edge_back(interrupted, 390, 80, 0, 500));
    assert(nj_edge_back(nj_edge_single(interrupted, true, 1), 390, 80, 0, 0));
    return 0;
}
