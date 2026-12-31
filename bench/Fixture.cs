// Local deterministic site for the two release binaries. No file access,
// remote assets, user data or external listeners. A page that reaches 'load'
// notifies us on a dedicated route so a failed navigation cannot look fast.
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;

public sealed class LightningTestSite : IDisposable
{
    // Separate from the performance document. The ledger observes requests
    // that reached the server, independent of the plugin's own counters.
    public bool ProbeAds { get; set; }
    public readonly ConcurrentDictionary<string,int> Requests = new();
    private const string Mix = @"<!doctype html><meta charset=utf-8><title>Filter fixture</title>
<link rel=icon href='data:,'><h1>Filter fixture</h1>
<script>
const jobs = [];
for(let i=0;i<12;i++) {
  for(const route of ['/assets/ads/banner.js','/ads/banner.js','/ads-news/app.js','/assets/app.js?redirect=/ads/']) {
    jobs.push(new Promise(done => {
      const s = document.createElement('script');
      s.onload = s.onerror = done;
      s.src = route + (route.includes('?') ? '&' : '?') + 'v=' + i;
      document.head.appendChild(s);
    }));
  }
  jobs.push(fetch('/ads/accounts.json?v='+i),fetch('/adserver/status.json?v='+i));
}
Promise.allSettled(jobs).then(()=>fetch('/ready/1'));
</script>";
    public bool ProbePermission { get; set; }
    private readonly TcpListener server = new TcpListener(IPAddress.Loopback, 0);
    private readonly ConcurrentDictionary<int, byte> loaded = new();
    private readonly string rows = string.Concat(Enumerable.Range(1, 120).Select(i =>
        $"<article><b>Entry {i}</b><p>Local measurement page. No external assets, fonts or animation.</p></article>"));
    public int Port => ((IPEndPoint)server.LocalEndpoint).Port;
    public int Loaded => loaded.Count;
    public bool CheckCookieIsolation { get; set; }
    public readonly ConcurrentDictionary<int, bool> ReceivedNormalCookie = new();
    public int[] LoadedIds => loaded.Keys.OrderBy(id => id).ToArray();
    public void Reset() => loaded.Clear();
    public LightningTestSite() { server.Start(); _ = Listen(); }
    public void Dispose() => server.Stop();
    private async Task Listen()
    {
        try { while (true) _ = Respond(await server.AcceptTcpClientAsync()); }
        catch (SocketException) { }
        catch (ObjectDisposedException) { }
    }
    private async Task Respond(TcpClient client)
    {
        using (client)
        try
        {
            var stream = client.GetStream();
            var header = new byte[8192];
            var length = 0;
            string request;
            do {
                var count = await stream.ReadAsync(header, length, header.Length-length)
                    .WaitAsync(TimeSpan.FromSeconds(5));
                if (count == 0) return;
                length += count;
                request = Encoding.ASCII.GetString(header, 0, length);
            } while (!request.Contains("\r\n\r\n") && length < header.Length);
            var path = request.Split(' ').ElementAtOrDefault(1) ?? "";
            var pieces = path.Split('/');
            var body = "";
            var cookieHeader = "";
            var status = "404 Not Found";
            if (pieces.Length == 3 && int.TryParse(pieces[2], out var id) && id > 0 && id <= 10)
            {
                if (pieces[1] == "page")
                {
                    if (CheckCookieIsolation) {
                        ReceivedNormalCookie[id] = request.Contains("lightning_fixture=normal");
                        if (id == 1) cookieHeader = "Set-Cookie: lightning_fixture=normal; Path=/; HttpOnly; SameSite=Lax\r\n";
                    }
                    body = $"<!doctype html><meta charset=utf-8><title>Lightning test {id}</title>"
                        + "<link rel=icon href='data:,'><style>body{background:#151515;color:#fafafa;"
                        + "font:16px system-ui;max-width:72ch;margin:48px auto}article{border-top:1px solid #666;"
                        + "padding:10px 0}b{color:#ffd400}</style>"
                        + (ProbePermission ? "<button id=probe></button><script>"
                            + "const b=document.querySelector('#probe');b.textContent='Probe '+Notification.permission;"
                            + "b.onclick=async()=>{b.textContent='Answer '+await Notification.requestPermission()}</script>" : "")
                        + $"<h1>Local benchmark {id}</h1>{rows}"
                        + $"<script>addEventListener('load',()=>fetch('/ready/{id}'))</script>";
                    status = "200 OK";
                }
                else if (pieces[1] == "ready") { loaded[id]=1; status="204 No Content"; }
            }
            if (ProbeAds && path == "/page/1") body = Mix;
            var mime = "text/html";
            if (ProbeAds && path.Contains("?")) {
                var file = path.Split('?')[0];
                Requests.AddOrUpdate(file,1,(_,hits) => hits+1);
                status = "200 OK";
                mime = file.EndsWith(".js") ? "application/javascript" : "application/json";
                body = "{}";
            }
            var reply = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\n{cookieHeader}Content-Type: {mime}\r\n"
                + $"Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {body.Length}\r\n\r\n{body}");
            await stream.WriteAsync(reply, 0, reply.Length);
        }
        catch (IOException) { }
        catch (TimeoutException) { }
        catch (SocketException) { }
    }
}

public static class BenchmarkWindow
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }

    [DllImport("user32")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] private static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32")] private static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32")] private static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32")] private static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);

    public static bool RequestClose(IntPtr hwnd, int pid) =>
        hwnd != IntPtr.Zero && GetWindowThreadProcessId(hwnd, out int owner) != 0 && owner == pid
        && PostMessage(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero);

    public static bool IsVisible(IntPtr window, int pid) =>
        window != IntPtr.Zero && GetWindowThreadProcessId(window, out int owner) != 0
        && pid == owner && IsWindowVisible(window);

    public static string Geometry(IntPtr window, int pid)
    {
        if (!IsVisible(window, pid) || !GetClientRect(window, out Rect rect))
            throw new InvalidOperationException("Missing benchmark window");
        return $"{rect.Right - rect.Left}x{rect.Bottom - rect.Top}@{GetDpiForWindow(window)}dpi";
    }
}
