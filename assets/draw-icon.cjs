/**
 * Optional artwork tool. Run with Node and sharp installed to redraw tokn.ico.
 * Cargo embeds the finished icon without using either tool.
 */
const fs = require('node:fs')
const path = require('node:path')
const sharp = require('sharp')

const sizes = [16, 20, 24, 28, 32, 36, 40, 48, 64, 80, 96, 128, 256]

// Preserve the original 24-unit dashboard mark. Centre the bar optically,
// snapping horizontal edges to whole rows for common taskbar scales.
const hinted = {
  //   bar left, top, right, base, inset   stem y, left, right, end   dash left, right, end
  16: [2.85, 2, 15,    5, 1,               6, 6,     9.9,  14,        11.4,  14,   11],
  20: [3.4,  3, 18.75, 6, 1.5,             8, 7.5,  12.4,  17,        14.1,  17.4, 14],
  28: [4.6,  4, 26.5,  8, 2.1,            10, 10.25,17.25, 24,        19.6,  24.3, 20],
  32: [5,    4, 30,    9, 1.9,            12, 11.75,19.75, 28,        22.4,  27.7, 23],
}
function mark(n) {
  const shape = hinted[n] || [3.75,3,22.75,7,1.25, 9,8.75,14.75,21, 16.75,20.75,17].map(x => x*n/24)
  const [left, top, right, bottom, foot, y, a, b, end, c, d, tip] = shape
  const bar = (x1, x2, y1, y2, slant) =>
    `M${x1} ${y1} H${x2} L${x2-slant} ${y2} H${x1-slant} Z`
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${8*n}" height="${8*n}" viewBox="0 0 ${n} ${n}">
    <rect width="${n}" height="${n}" rx="${5*n/24}" fill="#1d2330"/>
    <path fill="#f6f7fa" d="
      ${bar(left, right, top, bottom, left-foot)}
      ${bar(a, b, y, end, (end-y)*7/12)}
      ${bar(c, d, y, tip, (tip-y)*4.5/8)}"/>
  </svg>`
}
async function generate() {
  const header = Buffer.alloc(6 + sizes.length*16)
  header.writeUInt16LE(1, 2)
  header.writeUInt16LE(sizes.length, 4)
  const images = []
  let offset = header.length
  for (const n of sizes) {
    const png = await sharp(Buffer.from(mark(n))).resize(n, n, {kernel: 'linear'}).png().toBuffer()
    const pos = 6 + images.length*16
    header[pos] = header[pos+1] = n % 256
    header.writeUInt16LE(1, pos+4)
    header.writeUInt16LE(32, pos+6)
    header.writeUInt32LE(png.length, pos+8)
    header.writeUInt32LE(offset, pos+12)
    images.push(png)
    offset += png.length
  }
  fs.writeFileSync(path.join(__dirname, 'tokn.ico'), Buffer.concat([header,...images]))
}
generate()
