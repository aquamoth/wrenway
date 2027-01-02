// Serves the floor plan test page over HTTPS with a self-signed certificate, like the router's own page.
//   node serve.mjs <folder for the certificate and the recordings> [port]
// Keep that folder outside the repository: a recording shows the inside of a home.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { networkInterfaces } from 'node:os';
import { join } from 'node:path';

const [dir, port = '8443'] = process.argv.slice(2);
if (!dir) { console.error('Usage: node serve.mjs <folder> [port]'); process.exit(2); }
mkdirSync(dir, { recursive: true, mode: 0o700 });
const key = join(dir, 'key.pem'), cert = join(dir, 'cert.pem');
const ips = Object.values(networkInterfaces()).flat().filter(a => a.family === 'IPv4').map(a => a.address);
// Made once and kept, so the phone is asked about it once. Same kind as the router's (certificate.rs).
if (!existsSync(cert)) {
  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes', '-days', '2900000', '-subj', '/CN=ar-test',
    '-addext', `subjectAltName=${['DNS:localhost', ...ips.map(ip => `IP:${ip}`)].join(',')}`, '-addext', 'basicConstraints=critical,CA:FALSE',
    '-addext', 'keyUsage=critical,digitalSignature', '-addext', 'extendedKeyUsage=serverAuth', '-keyout', key, '-out', cert], { stdio: 'ignore' });
}
const headers = { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store',
  // Nothing but this server can be reached from the page.
  'content-security-policy': "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src blob:; connect-src 'self'" };
const say = (req, what) => console.log(new Date().toISOString(), req.socket.remoteAddress, what);

createServer({ key: readFileSync(key), cert: readFileSync(cert) }, (req, res) => {
  if (req.method === 'GET' && req.url === '/') {
    say(req, 'page ' + req.headers['user-agent']);
    res.writeHead(200, headers).end(readFileSync(new URL('index.html', import.meta.url)));
  } else if (req.method === 'POST' && req.url === '/walks') {
    const parts = []; let size = 0;
    req.on('data', d => { size += d.length; if (size > 5e6) req.destroy(); else parts.push(d); });
    req.on('end', () => {
      try {
        const walk = JSON.parse(Buffer.concat(parts));
        const file = join(dir, `plan-${new Date().toISOString().replace(/[:.]/g, '-')}.json`);
        writeFileSync(file, JSON.stringify(walk), { mode: 0o600 }); say(req, 'walk ' + file); res.writeHead(204).end();
      } catch { res.writeHead(400).end(); }
    });
  } else res.writeHead(404).end();
}).on('tlsClientError', (e, s) => console.log(new Date().toISOString(), s.remoteAddress, 'TLS', e.code)).listen(+port, '0.0.0.0', () => console.log(`Serving on ${ips.map(ip => `https://${ip}:${port}`).join('  ')}`));
