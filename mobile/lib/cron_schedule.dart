/// Plain-words schedules for routines: `0 9 * * *` reads 「每天 9:00」 /
/// "Every day at 9:00". Anything that has no short phrasing keeps the
/// gateway's own text, so a schedule is never hidden or guessed at.
library;

/// The gateway's own text for a job's schedule, unformatted.
String rawScheduleText(Map<String, dynamic> job) {
  final schedule = job['schedule'];
  return (job['schedule_display'] ??
          (schedule is Map<String, dynamic>
              ? schedule['display'] ?? schedule['expr']
              : schedule) ??
          '')
      .toString();
}

/// [job]'s schedule in plain words; [english] picks the language.
String describeSchedule(Map<String, dynamic> job, {bool english = false}) {
  final raw = rawScheduleText(job).trim();
  final words = _Words(english);
  final schedule = job['schedule'];
  if (schedule is Map<String, dynamic>) {
    final kind = schedule['kind'];
    final minutes = schedule['minutes'];
    if (kind == 'interval' && minutes is int && minutes > 0) {
      return words.every(minutes);
    }
    final runAt = schedule['run_at'];
    if (kind == 'once' && runAt is String) {
      final at = DateTime.tryParse(runAt);
      if (at != null) return words.once(at.toLocal());
    }
    final expr = schedule['expr'];
    if (expr is String) return describeCron(expr, english: english) ?? raw;
  } else if (schedule is String) {
    return describeCron(schedule, english: english) ??
        _describeEvery(schedule, words) ??
        raw;
  }
  return describeCron(raw, english: english) ??
      _describeEvery(raw, words) ??
      raw;
}

String? _describeEvery(String text, _Words words) {
  final match = RegExp(r'^every\s+(\d+)\s*([mhd])$').firstMatch(text.trim());
  if (match == null) return null;
  final n = int.parse(match[1]!);
  if (n <= 0) return null;
  return words.every(n * const {'m': 1, 'h': 60, 'd': 1440}[match[2]]!);
}

/// A five-field cron expression (or `@daily` and friends) in plain words,
/// or null when it has no short phrasing.
String? describeCron(String expression, {bool english = false}) {
  final words = _Words(english);
  final text = expression.trim().toLowerCase();
  switch (text) {
    case '@hourly':
      return words.hourly(0);
    case '@daily' || '@midnight':
      return words.daily([0], 0);
    case '@weekly':
      return words.weekly([0], [0], 0);
    case '@monthly':
      return words.monthly(1, [0], 0);
  }
  final fields = text.split(RegExp(r'\s+'));
  if (fields.length != 5) return null;
  final [minute, hour, day, month, weekday] = fields;
  if (month != '*') return null;

  final step = RegExp(r'^\*/(\d+)$');
  // Every n minutes.
  if (step.firstMatch(minute) case final m?
      when hour == '*' && day == '*' && weekday == '*') {
    final n = int.parse(m[1]!);
    return n > 0 && n < 60 ? words.every(n) : null;
  }
  final at = _number(minute, 0, 59);
  if (at == null) return null;
  if (day == '*' && weekday == '*') {
    if (hour == '*') return words.hourly(at);
    if (step.firstMatch(hour) case final h? when at == 0) {
      final n = int.parse(h[1]!);
      return n > 0 && n < 24 ? words.every(n * 60) : null;
    }
  }
  final hours = _list(hour, 0, 23);
  if (hours == null) return null;
  if (day == '*' && weekday == '*') return words.daily(hours, at);
  if (day == '*') {
    final days = _weekdays(weekday);
    return days == null ? null : words.weekly(days, hours, at);
  }
  if (weekday == '*') {
    final date = _number(day, 1, 31);
    return date == null ? null : words.monthly(date, hours, at);
  }
  return null;
}

int? _number(String text, int min, int max) {
  final value = int.tryParse(text);
  return value != null && value >= min && value <= max ? value : null;
}

/// `9`, `9,18` or `8-10` as sorted values, or null.
List<int>? _list(String text, int min, int max) {
  final values = <int>{};
  for (final part in text.split(',')) {
    final range = part.split('-');
    if (range.length == 1) {
      final value = _number(part, min, max);
      if (value == null) return null;
      values.add(value);
    } else if (range.length == 2) {
      final from = _number(range[0], min, max);
      final to = _number(range[1], min, max);
      if (from == null || to == null || from > to) return null;
      values.addAll([for (var v = from; v <= to; v++) v]);
    } else {
      return null;
    }
  }
  return values.isEmpty ? null : (values.toList()..sort());
}

const _dayNames = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'];

/// Weekdays 0 (Sunday) to 6, from numbers (7 is Sunday too) or names.
List<int>? _weekdays(String text) {
  var normalized = text;
  for (final (index, name) in _dayNames.indexed) {
    normalized = normalized.replaceAll(name, '$index');
  }
  final values = _list(normalized, 0, 7);
  if (values == null) return null;
  return ({for (final v in values) v % 7}.toList()..sort());
}

class _Words {
  const _Words(this.english);
  final bool english;

  static const _zhDays = ['日', '一', '二', '三', '四', '五', '六'];
  static const _enDays = [
    'Sunday',
    'Monday',
    'Tuesday',
    'Wednesday',
    'Thursday',
    'Friday',
    'Saturday',
  ];
  static const _enShort = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
  static const _enMonths = [
    'Jan',
    'Feb',
    'Mar',
    'Apr',
    'May',
    'Jun',
    'Jul',
    'Aug',
    'Sep',
    'Oct',
    'Nov',
    'Dec',
  ];

  String _clock(int hour, int minute) =>
      '$hour:${minute.toString().padLeft(2, '0')}';

  String _times(List<int> hours, int minute) =>
      hours.map((h) => _clock(h, minute)).join(english ? ', ' : '、');

  String every(int minutes) {
    if (minutes % 1440 == 0) {
      final days = minutes ~/ 1440;
      if (days == 1) return english ? 'Every day' : '每天';
      return english ? 'Every $days days' : '每 $days 天';
    }
    if (minutes % 60 == 0) {
      final hours = minutes ~/ 60;
      if (hours == 1) return english ? 'Every hour' : '每小时';
      return english ? 'Every $hours hr' : '每 $hours 小时';
    }
    return english ? 'Every $minutes min' : '每 $minutes 分钟';
  }

  String hourly(int minute) {
    if (english) {
      return 'Every hour at :${minute.toString().padLeft(2, '0')}';
    }
    return minute == 0 ? '每小时整点' : '每小时第 $minute 分钟';
  }

  String daily(List<int> hours, int minute) => english
      ? 'Every day at ${_times(hours, minute)}'
      : '每天 ${_times(hours, minute)}';

  String weekly(List<int> days, List<int> hours, int minute) {
    final times = _times(hours, minute);
    if (days.length == 7) return daily(hours, minute);
    if (_same(days, const [1, 2, 3, 4, 5])) {
      return english ? 'Weekdays at $times' : '工作日 $times';
    }
    if (_same(days, const [0, 6])) {
      return english ? 'Weekends at $times' : '周末 $times';
    }
    if (english) {
      final names = days.length == 1
          ? _enDays[days.single]
          : days.map((d) => _enShort[d]).join(', ');
      return 'Every $names at $times';
    }
    return '每周${days.map((d) => _zhDays[d]).join('、')} $times';
  }

  String monthly(int date, List<int> hours, int minute) {
    final times = _times(hours, minute);
    return english
        ? 'Monthly on the ${_ordinal(date)} at $times'
        : '每月 $date 日 $times';
  }

  String once(DateTime at) {
    final time = _clock(at.hour, at.minute);
    return english
        ? 'Once · ${_enMonths[at.month - 1]} ${at.day}, $time'
        : '一次 · ${at.month}月${at.day}日 $time';
  }

  static bool _same(List<int> a, List<int> b) =>
      a.length == b.length &&
      [for (var i = 0; i < a.length; i++) a[i] == b[i]].every((x) => x);

  static String _ordinal(int n) {
    if (n % 100 >= 11 && n % 100 <= 13) return '${n}th';
    return '$n${const {1: 'st', 2: 'nd', 3: 'rd'}[n % 10] ?? 'th'}';
  }
}
