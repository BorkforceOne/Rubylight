# Text input field bounding rectangle & Quick Switcher UIA focus

- **Normalized text-field coordinates (`TextInputVersion` 3).** `0x553B` text-field notices now optionally include the focused field's normalized bounding rectangle on the streamed display (`field_rect`, bit 3 on the `0x553B` request) so mobile clients can keep auto-focused inputs above the on-screen keyboard (#308).
- **Web console Quick Switcher focus detection.** `QuickSwitcher` now sets `aria-activedescendant` only after arrow-key navigation so Chromium's UI Automation focus event lands on the search box itself rather than the first result option (#308).
