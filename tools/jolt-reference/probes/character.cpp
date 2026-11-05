// Character cross-check scenes, mirrored by the luna-physics character scenario tests.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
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

struct Scene {
  BPL bpl; OVB ovb; OLP olp;
  PhysicsSystem ps;
  TempAllocatorImpl temp{16 << 20};
  JobSystemSingleThreaded js{cMaxPhysicsJobs};
  Ref<CharacterVirtual> ch;
  float dt = 1.0f / 60.0f;
  Vec3 horizontal = Vec3::sZero();
  Scene() {
    ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
    BodyCreationSettings floor(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING);
    ps.GetBodyInterface().CreateAndAddBody(floor, EActivation::DontActivate);
  }
  void create(RVec3 pos) {
    CharacterVirtualSettings s;
    s.mShape = RotatedTranslatedShapeSettings(Vec3(0, 0.5f * 1.35f + 0.3f, 0), Quat::sIdentity(), new CapsuleShape(0.5f * 1.35f, 0.3f)).Create().Get();
    s.mSupportingVolume = Plane(Vec3::sAxisY(), -1.35f);
    ch = new CharacterVirtual(&s, pos, Quat::sIdentity(), 0, &ps);
  }
  void step() {
    ps.Update(dt, 1, &temp, &js);
    Vec3 vert(0, ch->GetLinearVelocity().GetY(), 0);
    Vec3 gv = ch->GetGroundVelocity();
    Vec3 v = (ch->GetGroundState() == CharacterBase::EGroundState::OnGround && vert.GetY() - gv.GetY() < 0.1f) ? gv : vert;
    v += ps.GetGravity() * dt;
    v += horizontal;
    ch->SetLinearVelocity(v);
    CharacterVirtual::ExtendedUpdateSettings us;
    ch->ExtendedUpdate(dt, ps.GetGravity(), us, ps.GetDefaultBroadPhaseLayerFilter(L::MOVING), ps.GetDefaultLayerFilter(L::MOVING), {}, {}, temp);
  }
};

int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();

  // 1. Walk up the 10 step stairs of the stair test at 4 m/s, 60 Hz.
  {
    Scene sc;
    TriangleList tris;
    for (int i = 0; i < 10; ++i) {
      Vec3 base(0, 0.3f * i, 0.3f * i);
      Vec3 b1 = base + Vec3(2, 0, 0), s1 = b1 + Vec3(0, 0.3f, 0), p1 = s1 + Vec3(0, 0, 0.3f);
      Vec3 w(-4, 0, 0), b2 = b1 + w, s2 = s1 + w, p2 = p1 + w;
      tris.push_back(Triangle(s1, b1, s2)); tris.push_back(Triangle(b1, b2, s2));
      tris.push_back(Triangle(s1, p2, p1)); tris.push_back(Triangle(s1, s2, p2));
    }
    MeshShapeSettings mesh(tris); mesh.SetEmbedded();
    sc.ps.GetBodyInterface().CreateAndAddBody(BodyCreationSettings(&mesh, RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING), EActivation::DontActivate);
    sc.create(RVec3(0, 0, -2));
    sc.horizontal = Vec3(0, 0, 4);
    for (int i = 1; i <= 90; ++i) {
      sc.step();
      if (i % 10 == 0) { RVec3 p = sc.ch->GetPosition(); printf("stairs %d %.6f %.6f %.6f %d\n", i, p.GetX(), p.GetY(), p.GetZ(), (int)sc.ch->GetGroundState()); }
    }
  }

  // 2. Push a 10 kg box (0.5 m cube, friction 0.2) along the floor at 2 m/s for 2 s.
  {
    Scene sc;
    BodyCreationSettings box(new BoxShape(Vec3(0.25f, 0.5f, 0.25f)), RVec3(1, 0.5f, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
    box.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
    box.mMassPropertiesOverride.mMass = 10.0f;
    BodyID id = sc.ps.GetBodyInterface().CreateAndAddBody(box, EActivation::Activate);
    sc.create(RVec3::sZero());
    sc.horizontal = Vec3(2, 0, 0);
    for (int i = 1; i <= 120; ++i) {
      sc.step();
      if (i % 20 == 0) { RVec3 p = sc.ch->GetPosition(); RVec3 b = sc.ps.GetBodyInterface().GetPosition(id); printf("push %d %.6f %.6f %.6f %.6f %.6f %.6f\n", i, p.GetX(), p.GetY(), p.GetZ(), b.GetX(), b.GetY(), b.GetZ()); }
    }
  }
  return 0;
}
