# Updating and going back
- **`--creds` after a new installation.** `butterpollo.exe --creds <name> <password>` now saves the sign-in for the installed Rubylight even before any setting was saved. Until now it went to a portable copy's profile, and the console did not know the name.
- **Going back to an older version.** An older installer now says how: remove Rubylight in Windows Settings under Apps without the factory reset, then run it again. Settings and paired devices stay.
- **Drivers without internet.** If Windows cannot check a driver's signature because the PC is offline, setup now says so and what to do. The previous driver keeps working.
- **Nothing half written stays.** If the PC lost power during an update, the previous version came back, but the file being written at that moment stayed in the program folder, even after uninstalling. The next update and the uninstaller now remove it.
