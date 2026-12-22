pub const Error = error{ EmptyCommand, CommandTooLong, TooManyArguments, InvalidCharacter, UnknownCommand };
pub const max_command: usize = 128;
pub const max_args: usize = 8;
pub const Command = enum { help, apps, settings, files, network, system };
pub const Parsed = struct { command: Command, args: [max_args][]const u8, count: usize };
pub fn parse(line: []const u8) Error!Parsed {
    if (line.len == 0) return error.EmptyCommand;
    if (line.len > max_command) return error.CommandTooLong;
    var result = Parsed{ .command = .help, .args = undefined, .count = 0 };
    var iter = @import("std").mem.tokenizeAny(u8, line, " \t");
    while (iter.next()) |token| {
        if (result.count == max_args) return error.TooManyArguments;
        for (token) |c| if (c < 0x20 or c == 0x7f) return error.InvalidCharacter;
        result.args[result.count] = token;
        result.count += 1;
    }
    if (result.count == 0) return error.EmptyCommand;
    result.command = if (@import("std").mem.eql(u8, result.args[0], "help")) .help else if (@import("std").mem.eql(u8, result.args[0], "apps")) .apps else if (@import("std").mem.eql(u8, result.args[0], "settings")) .settings else if (@import("std").mem.eql(u8, result.args[0], "files")) .files else if (@import("std").mem.eql(u8, result.args[0], "network")) .network else if (@import("std").mem.eql(u8, result.args[0], "system")) .system else return error.UnknownCommand;
    return result;
}
test "terminal parser recognizes bounded built-in commands" {
    const t = @import("std").testing;
    const parsed = try parse("network status");
    try t.expectEqual(Command.network, parsed.command);
    try t.expectEqual(@as(usize, 2), parsed.count);
    try t.expectError(error.UnknownCommand, parse("rm -rf /"));
}
