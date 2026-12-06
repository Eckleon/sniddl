// Puts the Sniddl icon and version details into the native exe.
// Usage: node tools/stamp-exe.js <in.exe> <out.exe> <version>
const fs = require('fs');
const path = require('path');
const ResEdit = require('resedit');

const [, , input, output, version] = process.argv;
if (!input || !output || !version) {
  console.error('usage: node tools/stamp-exe.js <in.exe> <out.exe> <version>');
  process.exit(2);
}

const exe = ResEdit.NtExecutable.from(fs.readFileSync(input));
const res = ResEdit.NtExecutableResource.from(exe);

const ico = ResEdit.Data.IconFile.from(fs.readFileSync(path.join(__dirname, '..', 'native', 'assets', 'icon.ico')));
ResEdit.Resource.IconGroupEntry.replaceIconsForResource(
  res.entries, 1, 1033, ico.icons.map((i) => i.data)
);

const vi = ResEdit.Resource.VersionInfo.createEmpty();
const [a, b, c] = version.split('.').map((n) => parseInt(n, 10) || 0);
vi.setFileVersion(a, b, c, 0, 1033);
vi.setProductVersion(a, b, c, 0, 1033);
vi.setStringValues({ lang: 1033, codepage: 1200 }, {
  FileDescription: 'Sniddl',
  ProductName: 'Sniddl',
  CompanyName: 'Eckleon',
  FileVersion: version,
  ProductVersion: version,
  OriginalFilename: 'Sniddl.exe',
  InternalName: 'Sniddl',
  LegalCopyright: 'Eckleon',
});
vi.outputToResourceEntries(res.entries);

res.outputResource(exe);
fs.writeFileSync(output, Buffer.from(exe.generate()));
console.log('stamped', output);
