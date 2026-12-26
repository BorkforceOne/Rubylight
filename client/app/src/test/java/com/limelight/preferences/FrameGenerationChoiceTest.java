/** Which values of "Frame generation" a device is offered, and how stored ones read back. */
package com.limelight.preferences;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.Arrays;
import java.util.EnumSet;
import java.util.List;

public class FrameGenerationChoiceTest {
    private static final List<FrameGenerationChoice> ALL = Arrays.asList(FrameGenerationChoice.OFF, FrameGenerationChoice.LSFG3,
            FrameGenerationChoice.LSFG4, FrameGenerationChoice.AUTOMATIC, FrameGenerationChoice.OWN, FrameGenerationChoice.CHIP);

    @Test
    public void theChipsOwnSearchIsOfferedWhereTheChipMayHaveOne() {
        assertEquals(Arrays.asList(FrameGenerationChoice.OFF, FrameGenerationChoice.LSFG3, FrameGenerationChoice.LSFG4,
                        FrameGenerationChoice.AUTOMATIC, FrameGenerationChoice.OWN),
                FrameGenerationChoice.offered("Mali-G715", FrameGenerationChoice.OFF));
        // Chosen elsewhere, on this device or in a profile from another one: stays listed.
        for (String chip : new String[] {"Adreno (TM) 740", "", null}) {
            assertEquals(ALL, FrameGenerationChoice.offered(chip, FrameGenerationChoice.OWN));
        }
        assertEquals(ALL, FrameGenerationChoice.offered("Mali-G715", FrameGenerationChoice.CHIP));
        assertEquals(EnumSet.allOf(FrameGenerationChoice.class), EnumSet.copyOf(ALL));
        // A game or PC that follows the settings.
        assertEquals(5, FrameGenerationChoice.offered("PowerVR", null).size());
    }

    @Test
    public void storedValuesReadBackAndUnknownOnesAreOff() {
        for (FrameGenerationChoice choice : FrameGenerationChoice.values()) {
            assertEquals(choice, FrameGenerationChoice.fromPreference(choice.value));
            assertEquals("Lossless Scaling's is another kind", choice != FrameGenerationChoice.OFF && !choice.lossless(), choice.on());
            assertEquals(choice.lossless(), choice.losslessVersion() != 0);
        }
        assertEquals(FrameGenerationChoice.OFF, FrameGenerationChoice.fromPreference("true"));
        assertFalse(FrameGenerationChoice.fromPreference(null).on());
        assertTrue(FrameGenerationChoice.require("own").on());
    }

    @Test
    public void theNativeSideGetsItsOwnNumbers() {
        assertEquals(0, FrameGenerationChoice.AUTOMATIC.method());
        assertEquals(1, FrameGenerationChoice.OWN.method());
        assertEquals(2, FrameGenerationChoice.CHIP.method());
        assertThrows(IllegalStateException.class, FrameGenerationChoice.OFF::method);
        assertThrows(IllegalStateException.class, FrameGenerationChoice.LSFG3::method);
    }
}
