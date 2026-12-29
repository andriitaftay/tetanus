// node art/render.js          writes art/tetanus.png and art/tetanus.mp4 (needs Playwright and ffmpeg)
// node art/render.js 1 5 9    writes only still frames at those seconds, to look at
const { chromium } = require('playwright'), { spawn } = require('child_process'), path = require('path')
const at = f => path.join(__dirname, f), url = 'file://' + at('scene.html')
const times = process.argv.slice(2).map(Number)
;(async () => {
  const b = await chromium.launch()
  if (times.length) {
    const p = await b.newPage({ viewport: { width: 1280, height: 720 } })
    await p.goto(url + '#still')
    for (const t of times) { await p.evaluate(t => show(film(t)), t); await p.screenshot({ path: path.join(process.env.OUT || __dirname, `still-${t}.png`) }) }
    await p.goto('about:blank'); await p.goto(url + '#hero'); await p.setViewportSize({ width: 1280, height: 640 }); await p.screenshot({ path: path.join(process.env.OUT || __dirname, 'still-hero.png') })
    return b.close()
  }
  const h = await b.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 2 })
  await h.goto(url + '#hero'); await h.screenshot({ path: at('tetanus.png') })
  const fps = 30, n = 14 * fps, workers = 4, frames = new Array(n)
  await Promise.all([...Array(workers).keys()].map(async w => {
    const p = await b.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: 1.5 })
    await p.goto(url + '#still')
    for (let i = w; i < n; i += workers) { await p.evaluate(t => show(film(t)), i / fps); frames[i] = await p.screenshot({ type: 'jpeg', quality: 95 }) }
  }))
  await b.close()
  const ff = spawn('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'image2pipe', '-framerate', String(fps), '-c:v', 'mjpeg', '-i', '-', '-c:v', 'libx264', '-crf', '18', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', at('tetanus.mp4')], { stdio: ['pipe', 'inherit', 'inherit'] })
  for (const f of frames) ff.stdin.write(f)
  ff.stdin.end()
  await new Promise(r => ff.on('close', r))
})()
