// A small box sliding over a mesh whose edges are all active, with and without enhanced internal edge removal.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <cstdio>
using namespace JPH;
namespace L { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == L::MOVING || b == L::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == L::MOVING || b.GetValue() == 1; } };
int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  for (int enhanced = 0; enhanced < 2; ++enhanced) {
    PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    TriangleList triangles;
    for (int z = 0; z < 7; ++z)
      for (int x = 0; x < 7; ++x) {
        float fx = (float)x - 3.5f, fz = (float)z - 3.5f;
        triangles.push_back(Triangle(Vec3(fx, 0, fz), Vec3(fx, 0, fz + 1), Vec3(fx + 1, 0, fz + 1)));
        triangles.push_back(Triangle(Vec3(fx, 0, fz), Vec3(fx + 1, 0, fz + 1), Vec3(fx + 1, 0, fz)));
      }
    MeshShapeSettings mesh(triangles);
    mesh.mActiveEdgeCosThresholdAngle = -1.0f;
    BodyCreationSettings fs(mesh.Create().Get(), RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING);
    fs.mFriction = 0;
    bi.CreateAndAddBody(fs, EActivation::DontActivate);
    float slop = ps.GetPhysicsSettings().mPenetrationSlop;
    BodyCreationSettings s(new BoxShape(Vec3::sReplicate(0.1f)), RVec3(-3, 0.1f - slop, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
    s.mLinearDamping = 0; s.mAngularDamping = 0; s.mFriction = 0;
    s.mLinearVelocity = Vec3(3, 0, 0);
    s.mEnhancedInternalEdgeRemoval = enhanced != 0;
    BodyID id = bi.CreateAndAddBody(s, EActivation::Activate);
    for (int step = 0; step < 120; ++step)
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
    RVec3 p = bi.GetPosition(id); Vec3 v = bi.GetLinearVelocity(id);
    printf("enhanced=%d p=(%.6f %.6f %.6f) v=(%.6f %.6f %.6f)\n", enhanced, p.GetX(), p.GetY(), p.GetZ(), v.GetX(), v.GetY(), v.GetZ());
  }
}
