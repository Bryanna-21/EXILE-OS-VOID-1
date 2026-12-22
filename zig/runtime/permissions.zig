const manifest_mod = @import("manifest.zig");
/// This is a userspace policy filter only. It is not a kernel security boundary.
pub const Policy = struct {
    allowed: u8 = 0,
    pub fn permits(self: Policy, requested: u8) bool {
        return (requested & ~self.allowed) == 0;
    }
    pub fn permitsManifest(self: Policy, manifest: manifest_mod.Manifest) bool {
        return self.permits(manifest.permissions);
    }
};
test "userspace permission policy distinguishes declared and allowed bits" {
    const t = @import("std").testing;
    const policy = Policy{ .allowed = 2 | 8 };
    try t.expect(policy.permits(2));
    try t.expect(!policy.permits(2 | 1));
}
