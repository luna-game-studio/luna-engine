// Submerged volumes of seven shapes and a box tumbling in a current.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>
#include <Jolt/Physics/Collision/Shape/ConvexHullShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/OffsetCenterOfMassShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Collision/Shape/ScaledShape.h>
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

static void pv(const char *n, const Shape *s, Mat44 t, Vec3 scale, Plane p) {
  float tv, sv; Vec3 c;
  s->GetSubmergedVolume(t, scale, p, tv, sv, c);
  printf("%s total=%.7g sub=%.7g c=(%.7g %.7g %.7g)\n", n, tv, sv, c.GetX(), c.GetY(), c.GetZ());
}

int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;

  // Shape level values
  Mat44 t = Mat44::sRotationTranslation(Quat::sRotation(Vec3(1, 2, 3).Normalized(), 0.7f), Vec3(0.3f, 0.2f, -0.1f));
  Plane p = Plane::sFromPointAndNormal(Vec3(0, 0.1f, 0), Vec3(0.1f, 1, 0.2f).Normalized());
  Array<Vec3> tet = { Vec3(-2, 0, -2), Vec3(0, 0, 2), Vec3(2, 0, -2), Vec3(0, -2, 0) };
  RefConst<Shape> hull = ConvexHullShapeSettings(tet).Create().Get();
  pv("tet", hull, t, Vec3(1, 1, 1), p);
  pv("tet_scaled", hull, t, Vec3(-1, 1.5f, 2), p);
  RefConst<Shape> sphere = new SphereShape(1.3f);
  pv("sphere", sphere, t, Vec3(1, 1, 1), p);
  RefConst<Shape> box = new BoxShape(Vec3(1, 0.5f, 1.5f));
  pv("box", box, t, Vec3(1, 1, 1), p);
  RefConst<Shape> cyl = new CylinderShape(1.0f, 0.7f);
  pv("cylinder", cyl, t, Vec3(1, 1, 1), p);
  StaticCompoundShapeSettings sc;
  sc.AddShape(Vec3(2, 0, 0), Quat::sIdentity(), new SphereShape(2.0f));
  sc.AddShape(Vec3(-1, 0, 0), Quat::sRotation(Vec3::sAxisZ(), 0.3f), new BoxShape(Vec3(1, 0.5f, 0.7f)));
  RefConst<Shape> comp = sc.Create().Get();
  pv("compound", comp, t, Vec3(1, 1, 1), p);
  RefConst<Shape> ocom = OffsetCenterOfMassShapeSettings(Vec3(-1, 0.2f, 0), new BoxShape(Vec3(2, 0.25f, 0.25f))).Create().Get();
  pv("offset", ocom, t, Vec3(1, 1, 1), p);

  // Dynamic: a box floating
  PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
  BodyInterface &bi = ps.GetBodyInterface();
  BodyCreationSettings s(new BoxShape(Vec3(1, 0.5f, 1.5f)), RVec3(0, 2, 0), Quat::sRotation(Vec3::sAxisZ(), 0.3f), EMotionType::Dynamic, L::MOVING);
  s.mAllowSleeping = false;
  BodyID id = bi.CreateAndAddBody(s, EActivation::Activate);
  float dt = 1.0f / 60.0f;
  for (int step = 1; step <= 300; ++step) {
    bi.ApplyBuoyancyImpulse(id, RVec3(0, 0, 0), Vec3::sAxisY(), 1.25f, 0.5f, 0.05f, Vec3(0.2f, 0, 0.1f), ps.GetGravity(), dt);
    ps.Update(dt, 1, &temp, &js);
    if (step % 30 == 0) {
      RVec3 x = bi.GetCenterOfMassPosition(id); Quat q = bi.GetRotation(id);
      printf("step %d pos=(%.7g %.7g %.7g) rot=(%.7g %.7g %.7g %.7g)\n", step, x.GetX(), x.GetY(), x.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW());
    }
  }
}
