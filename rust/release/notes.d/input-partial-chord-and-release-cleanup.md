# Stuck-key prevention on partial keyboard injection
- **Stuck-key prevention during desktop transitions.** When Windows accepts only part of a synthetic modifier chord or refuses a key release during a desktop or UAC transition, the host now sends compensating releases immediately and retains any still-refused releases for disconnect cleanup instead of leaving modifiers or keys stuck down.
