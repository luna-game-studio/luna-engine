// What toString, toUTCString, toISOString, toDateString and toTimeString write for time
// values across their range, in UTC, and that Date.parse reads each back to the time value
// to the second (the millisecond for toISOString). Also the components a Date gives back,
// its weekday, and the Date made from components around the edges of months and years.

var times = [
    0, -1, 1, 1646130030123, -62198755200000, -62167219200001, 253402300799999, 253402300800000,
    8.64e15, -8.64e15, 951782400000, 951868800000, -2208988800000, 4107542400000, -12219292800000,
    1e12, -1e12, 2147483647000, -2147483648000, 1709164800123, 86399999, -86400000,
];
for (var i = 0; i < times.length; i++) {
    var d = new Date(times[i]), t = times[i], s = t - (((t % 1000) + 1000) % 1000);
    print(d.toString(), "|", d.toUTCString(), "|", d.toISOString(), "|", d.toDateString(), "|", d.toTimeString());
    print(Date.parse(d.toString()) === s, Date.parse(d.toUTCString()) === s, Date.parse(d.toISOString()) === t,
        d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMinutes(), d.getSeconds(),
        d.getMilliseconds());
}
var parts = [[2020, 1, 29], [2021, 1, 29], [1900, 1, 29], [2000, 1, 29], [2020, 11, 31, 23, 59, 59, 999],
    [2020, 12, 1], [2020, -1, 1], [2020, 0, 0], [2020, 0, 366], [99, 0], [100, 0], [-1, 0], [0, 0],
    [275760, 8, 13], [275760, 8, 13, 0, 0, 0, 1], [-271821, 3, 20], [-271821, 3, 19, 23, 59, 59, 999],
    [2020, 0, 1, 25, 61, 61, 1001], [2020, 0, 1, -1], [1e10, 0], [2020.9, 0.9, 1.9]];
for (var j = 0; j < parts.length; j++) {
    var p = parts[j], made = new Date(p[0], p[1], p[2] === undefined ? 1 : p[2], p[3] || 0, p[4] || 0, p[5] || 0, p[6] || 0);
    print(j, made.getTime(), Date.UTC(p[0], p[1], p[2], p[3], p[4], p[5], p[6]));
}
