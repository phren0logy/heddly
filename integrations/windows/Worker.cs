using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using Json = System.Collections.Generic.Dictionary<string,object>;

namespace Heddly {
    // One private process and ordered request stream for each editor.
    sealed class Worker : IDisposable {
        readonly Process child;
        readonly StreamWriter input;
        readonly SemaphoreSlim serial = new SemaphoreSlim(1, 1);
        readonly JavaScriptSerializer json = new JavaScriptSerializer();
        static readonly Encoding Utf8 = new UTF8Encoding(false, true);

        public static Process Start(string arguments) {
            var info = new ProcessStartInfo(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "heddly.exe"), arguments) {
                WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory,
                CreateNoWindow = true, UseShellExecute = false, RedirectStandardInput = true,
                RedirectStandardOutput = true, StandardOutputEncoding = Utf8
            };
            return Process.Start(info);
        }

        // One recommend request in its own process. Never through the ordered editor stream.
        public static Json Recommend(string text) {
            var json = new JavaScriptSerializer();
            using (var child = Start("api")) {
                using (var input = new StreamWriter(child.StandardInput.BaseStream, Utf8))
                    input.Write(json.Serialize(new { version = 2, op = "recommend", query = text, limit = 1 }));
                var output = child.StandardOutput.ReadToEndAsync();
                if (!output.Wait(30000)) {
                    try { child.Kill(); } catch (InvalidOperationException) {}
                    throw new TimeoutException("Finding a related tag took too long.");
                }
                child.WaitForExit();
                var reply = (Json)json.DeserializeObject(output.Result);
                if (reply.ContainsKey("error")) throw new InvalidOperationException((string)reply["error"]);
                return reply;
            }
        }

        public Worker() {
            child = Start("desktop");
            input = new StreamWriter(child.StandardInput.BaseStream, Utf8) { NewLine = "\n", AutoFlush = true };
        }

        public async Task<Json> Ask(object request) {
            var line = json.Serialize(request);
            if (Utf8.GetByteCount(line) >= 65536) throw new InvalidOperationException("Too much text. Shorten the request.");
            await serial.WaitAsync();
            try {
                await input.WriteLineAsync(line);
                var data = await child.StandardOutput.ReadLineAsync();
                if (data == null) throw new IOException("The Heddly worker stopped. Reopen the picker.");
                var reply = (Json)json.DeserializeObject(data);
                if (reply.ContainsKey("error")) throw new InvalidOperationException((string)reply["error"]);
                return reply;
            } finally { serial.Release(); }
        }

        public void Dispose() {
            try { child.StandardInput.Close(); }
            catch (IOException) {}
            child.Dispose();
        }
    }
}
