// petit-poucet widget for Ekiben. Read-only: no shell, no network, and no note's text is opened.
ObjC.import('Foundation');
var DAY = 86400000;
var files = $.NSFileManager.defaultManager;

function read(path) {
  var text = $.NSString.stringWithContentsOfFileEncodingError(path, $.NSUTF8StringEncoding, null);
  return text.isNil() ? null : text.js;
}
function localDay(ms) {
  var d = new Date(ms), two = function (n) { return (n < 10 ? '0' : '') + n; };
  return d.getFullYear() + '-' + two(d.getMonth() + 1) + '-' + two(d.getDate());
}
function setting(config, name, fallback) {
  var found = new RegExp('^' + name + '\\s*=\\s*(\\d+)', 'm').exec(config);
  return found ? Number(found[1]) : fallback;
}
function vaultIn(config) {
  var found = /^vault\s*=\s*(?:"(.*)"|'(.*)')/m.exec(config);
  return found ? found[1] || found[2] : null;
}

// What petit-poucet's loader counts: notes only at their exact depth, sync copies anywhere outside hidden folders.
function scan(vault) {
  var notes = [], conflicts = 0, walk = files.enumeratorAtPath(vault), entry;
  while (!(entry = walk.nextObject).isNil()) {
    var path = entry.js, folder = walk.fileAttributes.fileType.js === 'NSFileTypeDirectory';
    var copy = /\.sync-conflict-\d{8}-\d{6}-[0-9A-Z]{7}/.test(path);
    if (/(^|\/)\./.test(path) && (folder || !copy || path.indexOf('/') >= 0)) {
      if (folder) walk.skipDescendants;
      continue;
    }
    if (folder) continue;
    if (copy) { conflicts++; continue; }
    if (!/^(Preferences|(Projects|Topics)\/[^\/]+)\/[^\/]+\.md$/.test(path) || /^Projects\/[^\/]+\/_project\.md$/.test(path)) continue;
    notes.push({
      path: path.replace(/\.md$/, ''),
      changed: walk.fileAttributes.objectForKey('NSFileModificationDate').timeIntervalSince1970 * 1000
    });
  }
  return {notes: notes, conflicts: conflicts};
}

// One file per machine; a note's last read is the latest of them.
function lastReads(vault) {
  var last = {}, names = files.contentsOfDirectoryAtPathError(vault + '/.usage', null);
  if (names.isNil()) return last;
  ObjC.deepUnwrap(names).forEach(function (name) {
    if (!/^[^.]+\.json$/.test(name)) return;
    var notes;
    try { notes = JSON.parse(read(vault + '/.usage/' + name)).notes || {}; } catch (_) { return; }
    Object.keys(notes).forEach(function (path) {
      if (!last[path] || notes[path].last_read > last[path]) last[path] = notes[path].last_read;
    });
  });
  return last;
}

// petit-poucet's count and age rules. Session start also reminds when a session's notes overflow its byte budget;
// only petit-poucet can tell, so the widget never claims that no cleanup is due.
function cleanup(vault, config, notes, now) {
  var at = Date.parse((read(vault + '/.last-cleanup') || '').trim().replace(/(\.\d{3})\d*/, '$1'));
  var maxNotes = setting(config, 'cleanup_reminder_notes', 30), maxDays = setting(config, 'cleanup_reminder_days', 30);
  if (isNaN(at)) return {due: notes.length > maxNotes, label: 'Last cleanup', text: 'Never'};
  var days = Math.max(0, Math.floor((now - at) / DAY));
  var changed = notes.filter(function (n) { return n.changed > at; }).length;
  var span = days === 0 ? 'under a day' : days === 1 ? '1 day' : days + ' days';
  return {due: changed > maxNotes || days > maxDays, label: 'Since cleanup', text: changed + (changed === 1 ? ' edit in ' : ' edits in ') + span};
}

function perDay(notes, now) {
  var counts = {}, noon = new Date(now).setHours(12, 0, 0, 0), days = [];
  notes.forEach(function (n) { var day = localDay(n.changed); counts[day] = (counts[day] || 0) + 1; });
  for (var i = 29; i >= 0; i--) {
    var t = noon - i * DAY;
    days.push({t: Math.round(t / 1000), v: counts[localDay(t)] || 0});
  }
  return days;
}

function widget(vault, config, now) {
  var found = scan(vault), notes = found.notes;
  if (!notes.length) return {v: 1, status: 'muted', state: 'No notes yet', subtitle: 'Your agents save the first ones as you work'};
  var last = lastReads(vault), today = localDay(now), spark = perDay(notes, now), clean = cleanup(vault, config, notes, now);
  var readToday = notes.filter(function (n) { return last[n.path] === today; }).length;
  var unread = notes.filter(function (n) { return !last[n.path]; }).length;
  var week = spark.slice(-7).reduce(function (sum, d) { return sum + d.v; }, 0);
  var latest = notes.reduce(function (a, b) { return b.changed > a.changed ? b : a; });
  var rows = [
    {label: 'Latest', value: latest.path.split('/').pop().replace(/-/g, ' ')},
    {label: clean.label, value: clean.text, status: clean.due ? 'warn' : 'ok'}
  ];
  if (found.conflicts) rows.unshift({label: 'Sync conflicts', value: String(found.conflicts), status: 'warn'});
  var out = {
    v: 1,
    status: found.conflicts || clean.due ? 'warn' : 'ok',
    value: readToday, unit: 'read today', pin: readToday + ' read',
    tiles: [
      {label: 'Notes', value: String(notes.length)},
      {label: '7-day edits', value: String(week)},
      {label: 'Never opened', value: String(unread)}
    ],
    spark: spark, rows: rows
  };
  if (found.conflicts) out.state = 'Ask your agent to fix sync conflicts';
  else if (clean.due) out.state = 'Ask your agent to tidy your memory';
  return out;
}

function run(argv) {
  var given = JSON.parse(argv[0] || '{}').vault;
  var config = read($.NSHomeDirectory().js + '/.config/petit-poucet/config.toml') || '';
  var vault = given ? $(given).stringByExpandingTildeInPath.js : vaultIn(config);
  if (!vault) return JSON.stringify({v: 1, status: 'muted', state: 'Not set up', subtitle: 'Run petit-poucet setup in Terminal'});
  if (!files.fileExistsAtPath(vault)) return JSON.stringify({v: 1, status: 'error', state: 'Vault not found', subtitle: vault});
  return JSON.stringify(widget(vault, config, Date.now()));
}
