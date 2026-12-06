# State access from on-update handlers

- STATUS: OPEN
- PRIORITY: 40
- TAGS:

The reference lets a handler set vars and create nodes while handlers run.
Handlers here get only the update. Pass the state while
RunningOnUpdateHandlers and add handler-side sets to the golden generator.
