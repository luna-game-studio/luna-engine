// Three-link chains of every joint type (steps 30 and 60) and a gear pair.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/GroupFilterTable.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Constraints/PointConstraint.h>
#include <Jolt/Physics/Constraints/HingeConstraint.h>
#include <Jolt/Physics/Constraints/FixedConstraint.h>
#include <Jolt/Physics/Constraints/DistanceConstraint.h>
#include <Jolt/Physics/Constraints/ConeConstraint.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/Constraints/GearConstraint.h>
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

static void print(const char *name, int step, BodyInterface &bi, BodyID id) {
  RVec3 p = bi.GetCenterOfMassPosition(id); Quat q = bi.GetRotation(id);
  printf("%s step %d: p=(%.7f, %.7f, %.7f) q=(%.7f, %.7f, %.7f, %.7f)\n", name, step, p.GetX(), p.GetY(), p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW());
}

int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  const char *names[] = {"point", "distance", "hinge", "fixed", "cone", "swing_twist"};
  for (int joint = 0; joint < 6; ++joint) {
    PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    const int n = 3;
    Ref<GroupFilterTable> table = new GroupFilterTable(n);
    for (int a = 0; a < n; ++a) for (int b = 0; b < a; ++b) table->DisableCollision(a, b);
    Body *prev = &Body::sFixedToWorld;
    BodyID ids[n];
    for (int i = 0; i < n; ++i) {
      BodyCreationSettings s(new BoxShape(Vec3(0.5f, 0.1f, 0.1f), 0.05f), RVec3(i + 0.5f, 10, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
      s.mLinearDamping = 0; s.mAngularDamping = 0; s.mAllowSleeping = false;
      s.mCollisionGroup = CollisionGroup(table, 0, i);
      Body *b = bi.CreateBody(s); bi.AddBody(b->GetID(), EActivation::Activate); ids[i] = b->GetID();
      RVec3 p(i, 10, 0);
      TwoBodyConstraintSettings *cs;
      switch (joint) {
        case 0: { auto *c = new PointConstraintSettings; c->mPoint1 = c->mPoint2 = p; cs = c; break; }
        case 1: { auto *c = new DistanceConstraintSettings; c->mPoint1 = p - Vec3(0.1f, 0, 0); c->mPoint2 = p + Vec3(0.1f, 0, 0); cs = c; break; }
        case 2: { auto *c = new HingeConstraintSettings; c->mPoint1 = c->mPoint2 = p; c->mHingeAxis1 = c->mHingeAxis2 = Vec3::sAxisZ(); cs = c; break; }
        case 3: { auto *c = new FixedConstraintSettings; c->mPoint1 = c->mPoint2 = p; cs = c; break; }
        case 4: { auto *c = new ConeConstraintSettings; c->mPoint1 = c->mPoint2 = p; c->mHalfConeAngle = 0.25f * JPH_PI; cs = c; break; }
        default: { auto *c = new SwingTwistConstraintSettings; c->mPosition1 = c->mPosition2 = p; c->mNormalHalfConeAngle = c->mPlaneHalfConeAngle = 0.25f * JPH_PI; c->mTwistMinAngle = -0.1f * JPH_PI; c->mTwistMaxAngle = 0.1f * JPH_PI; cs = c; break; }
      }
      ps.AddConstraint(cs->Create(*prev, *b));
      prev = b;
    }
    for (int step = 1; step <= 60; ++step) {
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
      if (step % 30 == 0) print(names[joint], step, bi, ids[n - 1]);
    }
  }

  // Gears: spheres hinged to the world, gear 2 spun.
  {
    PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    Ref<GroupFilterTable> table = new GroupFilterTable(2);
    table->DisableCollision(0, 1);
    RVec3 p1(0, 3, 0), p2(0.5f + 2.0f + 0.02f, 3, 0);
    BodyCreationSettings s1(new SphereShape(0.5f), p1, Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
    BodyCreationSettings s2(new SphereShape(2.0f), p2, Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
    s1.mLinearDamping = s1.mAngularDamping = s2.mLinearDamping = s2.mAngularDamping = 0;
    s1.mCollisionGroup = CollisionGroup(table, 0, 0); s2.mCollisionGroup = CollisionGroup(table, 0, 1);
    Body *g1 = bi.CreateBody(s1); bi.AddBody(g1->GetID(), EActivation::Activate);
    Body *g2 = bi.CreateBody(s2); bi.AddBody(g2->GetID(), EActivation::Activate);
    HingeConstraintSettings h1; h1.mPoint1 = h1.mPoint2 = p1; h1.mHingeAxis1 = h1.mHingeAxis2 = Vec3::sAxisZ();
    HingeConstraintSettings h2; h2.mPoint1 = h2.mPoint2 = p2; h2.mHingeAxis1 = h2.mHingeAxis2 = Vec3::sAxisZ();
    Constraint *hc1 = h1.Create(Body::sFixedToWorld, *g1); ps.AddConstraint(hc1);
    Constraint *hc2 = h2.Create(Body::sFixedToWorld, *g2); ps.AddConstraint(hc2);
    GearConstraintSettings gs; gs.mHingeAxis1 = gs.mHingeAxis2 = Vec3::sAxisZ(); gs.SetRatio(100, 400);
    GearConstraint *gc = static_cast<GearConstraint *>(gs.Create(*g1, *g2));
    gc->SetConstraints(hc1, hc2); ps.AddConstraint(gc);
    bi.SetAngularVelocity(g2->GetID(), Vec3(0, 0, 3));
    for (int step = 1; step <= 60; ++step) {
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
      if (step % 30 == 0) {
        Vec3 w1 = bi.GetAngularVelocity(g1->GetID()), w2 = bi.GetAngularVelocity(g2->GetID());
        printf("gear step %d: w1=%.7f w2=%.7f\n", step, w1.GetZ(), w2.GetZ());
        print("gear1", step, bi, g1->GetID());
      }
    }
  }
}
