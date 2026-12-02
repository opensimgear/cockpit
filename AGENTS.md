# Cockpit repository guidance

## Current desktop release scope

ESP32 companions and Raspberry Pi Pico (Pico Debug/RP2040) are deferred for now. Do not start board-specific development, firmware builds, flashing, or qualification for either target, and do not treat either target as a desktop release gate unless the maintainer explicitly brings it back into scope. Preserve the existing implementation and documentation for later use. Keep shared desktop, browser, native, and host-side regression checks enabled.
