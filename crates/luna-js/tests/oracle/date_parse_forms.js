// Date.parse of ECMA-262's date-time string format and of the other forms official QuickJS
// reads, in UTC: every ISO form with and without an offset, its limits (24:00, expanded
// years, -000000, the range of time values), what toString and toUTCString write, RFC
// 2822's forms with zone names and offsets, month names and numbers in each order, two-digit
// years, AM and PM, comments in parentheses, and text that is no date.

var iso = [
    "2020", "2020-06", "2020-06-15", "2020-06-15T10:20", "2020-06-15T10:20:30", "2020-06-15T10:20:30.5",
    "2020-06-15T10:20:30.123456789Z", "2020-06-15T10:20+02:00", "2020-06-15T10:20:30.1-0130", "2020-06-15T24:00",
    "2020-06-15T24:00:00.001", "2020-06-15T23:59:59.999Z", "+002020-06-15", "-000001-01-01T00:00:00Z",
    "+275760-09-13T00:00:00Z", "+275760-09-13T00:00:00.001Z", "-271821-04-20T00:00:00Z",
    "-271821-04-19T23:59:59.999Z", "-000000-01-01T00:00:00Z", "2020-00-01", "2020-13-01", "2020-01-00",
    "2020-02-30", "2020-01-32", "2020-06-15T25:00", "2020-06-15T10:60", "2020-06-15T10:20:60",
    "2020-06-15T10:20Zx", "2020-06-15T10", "2020-06-15T", "2020-06-15T10:20+2", "2020-06-15T10:20+0200",
    "2020-06-15T10:20+24:00", "2020-06-15T10:20+23:59", "2020-06-15T10:20:30,5Z", "20200615", "2020-6-15",
    "002020-06-15", "+20200-06-15", "2020-06-15t10:20z",
];
for (var i = 0; i < iso.length; i++) print(iso[i], Date.parse(iso[i]));

var other = [
    "Tue Mar 01 2022", "Tue Mar 01 2022 10:20:30 GMT+0100", "Tue, 01 Mar 2022 10:20:30 GMT", "Mar 1 2022",
    "1 Mar 2022", "March 1, 2022 10:20 PM", "march 1 2022 12:00 am", "3/1/2022", "3/1/22", "1/3/49", "1/3/50",
    "2022/03/01 10:20:30", "2022-3-1 1:2:3", "Tue, 1 Mar 2022 10:20:30 +0530", "Tue, 01 Mar 2022 10:20:30 EST",
    "01 Mar 2022 10:20:30 PDT", "01 Mar 2022 10:20:30 CEST", "01 Mar 2022 10:20:30 UT", "01 Mar 2022 10:20 Z",
    "Mar 1 2022 12:00 AM", "Mar 1 2022 12:30 PM", "Mar 1 2022 1:30 PM", "Mar 1 2022 13:30 PM",
    "Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)", "Sat, 01 Jan -0001 00:00:00 GMT",
    "-1 Jan 1", "+1 Jan 1", "Jan 1 99", "Jan 1 100", "2022 Mar", "Mar 2022", "12:30", "garbage", "", "   ",
    "Mar", "1 2 3 4", "1 2 3", "Mar 32 2022", "Feb 30 2022", "Mar 1 2022 24:00", "Mar 1 2022 24:00:01",
    "Mar 1 2022 25:00", "(comment) Mar 1 2022", "Mar 1 2022 (a (nested) comment)", "Mar 1 2022 (unclosed",
    "Mar 1 2022)", "Tue Mar 01 2022 10:20:30 GMT+01", "Tue Mar 01 2022 10:20:30 GMT+1",
    "Tue Mar 01 2022 10:20:30 +01:30", "Tue Mar 01 2022 10:20:30 +013000", "2022-03-01 10:20:30.5 Z",
    "Mar 1, 2022, 10:20:30.123", "2022-03-01T10:20:30+05", "−000001-01-01T00:00:00Z",
    "Mar 1 2022 €", "Wednesday, March 1, 2022", "Mar-1-2022", "1.3.2022", "Mar 1 2022 10:20:30 GMT-1200",
    "Mar 1 2022 10:20:30 GMT+2400", "Mar 1 2022 10:20:30 GMT+0099", "Dec 31 275760", "Jan 1 -271822",
];
for (var j = 0; j < other.length; j++) print(other[j], Date.parse(other[j]));
