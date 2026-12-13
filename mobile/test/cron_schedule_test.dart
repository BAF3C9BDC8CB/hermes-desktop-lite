import 'package:flutter_test/flutter_test.dart';
import 'package:hermes_mobile/cron_schedule.dart';

Map<String, dynamic> cron(String expr) => {
  'schedule': {'kind': 'cron', 'expr': expr, 'display': expr},
  'schedule_display': expr,
};

void main() {
  String zh(String expr) => describeSchedule(cron(expr));
  String en(String expr) => describeSchedule(cron(expr), english: true);

  test('daily, weekly, weekday and weekend times', () {
    expect(zh('0 9 * * *'), '每天 9:00');
    expect(en('0 9 * * *'), 'Every day at 9:00');
    expect(zh('0 17 * * 5'), '每周五 17:00');
    expect(en('0 17 * * 5'), 'Every Friday at 17:00');
    expect(zh('30 8 * * 1-5'), '工作日 8:30');
    expect(en('30 8 * * MON-FRI'), 'Weekdays at 8:30');
    expect(zh('0 10 * * 0,6'), '周末 10:00');
    expect(en('0 10 * * 6,7'), 'Weekends at 10:00');
    expect(zh('0 9 * * 1,3,5'), '每周一、三、五 9:00');
    expect(en('0 9 * * 1,3,5'), 'Every Mon, Wed, Fri at 9:00');
    expect(zh('0 9 * * 7'), '每周日 9:00');
    expect(zh('0 9 * * 0-6'), '每天 9:00');
  });

  test('several hours, monthly, hourly and steps', () {
    expect(zh('0 9,18 * * *'), '每天 9:00、18:00');
    expect(en('5 9,18 * * *'), 'Every day at 9:05, 18:05');
    expect(zh('0 9 1 * *'), '每月 1 日 9:00');
    expect(en('0 9 1 * *'), 'Monthly on the 1st at 9:00');
    expect(en('0 9 22 * *'), 'Monthly on the 22nd at 9:00');
    expect(en('0 9 11 * *'), 'Monthly on the 11th at 9:00');
    expect(zh('0 * * * *'), '每小时整点');
    expect(zh('15 * * * *'), '每小时第 15 分钟');
    expect(en('5 * * * *'), 'Every hour at :05');
    expect(zh('*/15 * * * *'), '每 15 分钟');
    expect(en('0 */2 * * *'), 'Every 2 hr');
    expect(zh('@daily'), '每天 0:00');
    expect(en('@weekly'), 'Every Sunday at 0:00');
  });

  test('interval and one-off jobs', () {
    final interval = {
      'schedule': {'kind': 'interval', 'minutes': 30, 'display': 'every 30m'},
    };
    expect(describeSchedule(interval), '每 30 分钟');
    expect(
      describeSchedule({
        'schedule': {'kind': 'interval', 'minutes': 120},
      }, english: true),
      'Every 2 hr',
    );
    expect(describeSchedule({'schedule': 'every 1d'}), '每天');
    final at = DateTime(2026, 12, 20, 9, 5);
    final once = {
      'schedule': {'kind': 'once', 'run_at': at.toIso8601String()},
    };
    expect(describeSchedule(once), '一次 · 12月20日 9:05');
    expect(describeSchedule(once, english: true), 'Once · Dec 20, 9:05');
  });

  test('patterns without a short phrasing keep the raw text', () {
    expect(zh('0 9 1 1 *'), '0 9 1 1 *');
    expect(zh('0 9 1 * 1'), '0 9 1 * 1');
    expect(zh('15 */2 * * *'), '15 */2 * * *');
    expect(zh('0 9 L * *'), '0 9 L * *');
    expect(describeSchedule({'schedule_display': 'whenever'}), 'whenever');
    expect(describeSchedule({}), '');
  });
}
