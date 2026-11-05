// A stack of ten boxes with sleeping on: the step it falls asleep and the final positions.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <cstdio>
#include <cmath>
#include <vector>
#include <algorithm>
using namespace JPH;
namespace L { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == L::MOVING || b == L::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == L::MOVING || b.GetValue() == 1; } };
class Log : public ContactListener { public: bool on = false; void OnContactAdded(const Body &, const Body &, const ContactManifold &m, ContactSettings &) override { if (!on) return; printf("add n=(%g %g %g) depth=%g pts=%d\n", m.mWorldSpaceNormal.GetX(), m.mWorldSpaceNormal.GetY(), m.mWorldSpaceNormal.GetZ(), m.mPenetrationDepth, (int)m.mRelativeContactPointsOn1.size()); for (uint i = 0; i < m.mRelativeContactPointsOn1.size(); ++i) { Vec3 a = m.mRelativeContactPointsOn1[i]; printf("  p1 (%g %g %g)\n", a.GetX(), a.GetY(), a.GetZ()); } } };
int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
  BodyInterface &bi = ps.GetBodyInterface();
  BodyCreationSettings fs(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING);
  bi.CreateAndAddBody(fs, EActivation::DontActivate);
  std::vector<BodyID> ids;
  for (int i = 0; i < 10; ++i) {
    BodyCreationSettings s(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(0, 0.5f + i, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
    s.mLinearDamping = 0; s.mAngularDamping = 0;
    ids.push_back(bi.CreateAndAddBody(s, EActivation::Activate));
  }
  for (int step = 0; step < 2400; ++step) {
    ps.Update(1.0f / 60.0f, 1, &temp, &js);
    int active = 0; for (BodyID id : ids) active += bi.IsActive(id);
    if (active == 0) { printf("all asleep after step %d (%g s)\n", step + 1, (step + 1) / 60.0f); break; }
  }
  for (BodyID id : ids) { RVec3 p = bi.GetPosition(id); printf("(%.6f %.6f %.6f)\n", p.GetX(), p.GetY(), p.GetZ()); }
}
