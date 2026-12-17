solidedge-mcp @VERSION@
=======================

solidedge-mcp is an open-source Model Context Protocol (MCP) server for Siemens Solid Edge. An AI client starts it over stdio and uses it to look up the Solid Edge automation API from an index built on this computer from your own Solid Edge installation. It is a command-line server, not a desktop app: there is no Start menu entry.

Not affiliated with or endorsed by Siemens. Solid Edge is a trademark or registered trademark of Siemens Industry Software Inc. or its affiliates. Licensed under MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE in this folder).

Source, documentation and issues: https://github.com/Lipian-Labs/solidedge-mcp-rs


First steps
-----------

1. Open a NEW terminal (one opened before the installation does not see the PATH change) and check the installation:

       solidedge-mcp --version

2. Build the API index once from your Solid Edge installation. It needs Solid Edge on this computer and takes about a minute:

       solidedge-mcp index build
       solidedge-mcp index stats

   The installer does not do this for you. Every Windows user who runs the server builds their own index.

3. Optional: add the Solid Edge SDK (remarks, examples, guides) with `solidedge-mcp sdk install <downloaded archives>`, then run `solidedge-mcp index build` again. `solidedge-mcp sdk status` says what is there.


Add the server to your MCP client
---------------------------------

Most clients take a JSON entry like this one. Use the full path of the folder you installed into (JSON does not expand %LOCALAPPDATA%, and in JSON every backslash is doubled).

Installed for you only (the default, %LOCALAPPDATA%\Programs\solidedge-mcp; replace <you> with your user folder name):

    {
      "mcpServers": {
        "solidedge": {
          "command": "C:\\Users\\<you>\\AppData\\Local\\Programs\\solidedge-mcp\\solidedge-mcp.exe",
          "args": ["serve"]
        }
      }
    }

Installed for everyone on the computer:

    {
      "mcpServers": {
        "solidedge": {
          "command": "C:\\Program Files\\solidedge-mcp\\solidedge-mcp.exe",
          "args": ["serve"]
        }
      }
    }

With the install folder on PATH, "command": "solidedge-mcp" also works for clients that search PATH when they start a server; the full path works with every client.

The server runs read-only by default. Add "env": {"SE_MCP_MODE": "engineer"} to the entry to let the client set the SDK up for you.


Where your data lives
---------------------

The installer puts only these four files in the install folder. Your data is per user and is not touched by the installer, by an upgrade or by uninstalling:

    %LOCALAPPDATA%\solidedge-mcp-rs\index.db       the API index (or wherever SE_MCP_INDEX points)
    %LOCALAPPDATA%\solidedge-mcp-rs\help-cache\    decompiled SDK help (or SE_MCP_HELP_CACHE)
    %LOCALAPPDATA%\solidedge-mcp-rs\SDK\           the per-user SDK copy, when `sdk install` used it

Settings are environment variables (SE_MCP_MODE, SE_MCP_INDEX, SE_MCP_INSTALL, SE_MCP_SDK, SE_MCP_HELP_CACHE) and live wherever you set them.


Uninstall
---------

Use Settings > Apps > Installed apps (or Add/Remove Programs) and remove "solidedge-mcp". This removes the files above from the install folder and the PATH entry the installer added, nothing else. To remove your data too, delete the folder %LOCALAPPDATA%\solidedge-mcp-rs yourself (each user who used the server has one).
