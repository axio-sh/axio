"""Stub servers bind to 127.0.0.1 without a reverse lookup.

`http.server.HTTPServer.server_bind` names the server with
`socket.getfqdn(host)`. On hosted macOS runners that reverse lookup of
127.0.0.1 waits 35 s for a DNS answer that never comes, once per script.
Importing this module keeps the bind and skips the lookup.
"""
import http.server
import socketserver


def _bind(self):
    socketserver.TCPServer.server_bind(self)
    self.server_name = "localhost"
    self.server_port = self.server_address[1]


http.server.HTTPServer.server_bind = _bind
