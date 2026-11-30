# Teams CLI preview

Teams Companion downloads a platform-specific CLI and verifies its SHA-256 checksum before installation. This preview includes Microsoft Graph for work or school accounts on Windows, macOS and Linux.

For personal or work or school chats on macOS and Linux (including WSL), choose **On-demand browser** to close the dedicated browser after each request, or **Dedicated browser** to keep it running while connected. Sign in to the separate profile in a visible browser first. Connecting can reopen your last conversation and mark it as read. On-demand chats refresh when requested.

Existing desktop or regular browser profiles need a separate sign-in to use browser chats in this preview. On Windows, run the Linux extension host and CLI in WSL for browser chats. Live work or school chat access in a licensed tenant still needs verification.

For command-line clients that need a local port, start the service in a terminal with an on-demand profile:

```sh
teams --profile work --yes desktop chat-port
```

In another terminal, run `teams --profile work --yes --via-chat-port chats list`. The port accepts only authenticated chat commands for that profile. Replies require both a writable profile and the explicit service option `--allow-replies`. Close the first terminal to stop the service.
