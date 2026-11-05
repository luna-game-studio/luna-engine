// Vehicle cross-check: the car of the wheeled vehicle tests driving on the floor, every step (EVERY=n prints every n-th).
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/OffsetCenterOfMassShape.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>
#include <Jolt/Physics/Vehicle/TrackedVehicleController.h>
#include <cstdio>
#include <cstring>
#include <cstdlib>
using namespace JPH;
namespace L { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == L::MOVING || b == L::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == L::MOVING || b.GetValue() == 1; } };

static void dump(const char *tag, int step, BodyInterface &bi, BodyID id, VehicleConstraint *v) {
  RVec3 p = bi.GetPosition(id); Quat q = bi.GetRotation(id); Vec3 lv = bi.GetLinearVelocity(id); Vec3 av = bi.GetAngularVelocity(id);
  printf("%s %d p=(%.9g %.9g %.9g) q=(%.9g %.9g %.9g %.9g) v=(%.9g %.9g %.9g) w=(%.9g %.9g %.9g)", tag, step, (double)p.GetX(), (double)p.GetY(), (double)p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW(), lv.GetX(), lv.GetY(), lv.GetZ(), av.GetX(), av.GetY(), av.GetZ());
  if (v) {
    auto *c = static_cast<WheeledVehicleController *>(v->GetController());
    printf(" gear=%d rpm=%.9g\n", c->GetTransmission().GetCurrentGear(), c->GetEngine().GetCurrentRPM());
    int i = 0;
    for (const Wheel *w : v->GetWheels()) {
      printf("  w%d c=%d len=%.9g av=%.9g", i++, w->HasContact(), w->GetSuspensionLength(), w->GetAngularVelocity());
      if (w->HasContact()) printf(" n=(%.9g %.9g %.9g) cp=(%.9g %.9g %.9g) L=%.9g/%.9g/%.9g", w->GetContactNormal().GetX(), w->GetContactNormal().GetY(), w->GetContactNormal().GetZ(), (double)w->GetContactPosition().GetX(), (double)w->GetContactPosition().GetY(), (double)w->GetContactPosition().GetZ(), w->GetSuspensionLambda(), w->GetLongitudinalLambda(), w->GetLateralLambda());
      printf("\n");
    }
  } else printf("\n");
}

int main() {
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  PhysicsSystem ps; ps.Init(1024, 0, 4096, 1024, bpl, ovb, olp);
  BodyInterface &bi = ps.GetBodyInterface();
  BodyCreationSettings fs(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, L::NON_MOVING);
  bi.CreateAndAddBody(fs, EActivation::DontActivate);

  const float hw = 0.9f, hh = 0.2f, hl = 2.0f, r = 0.3f, width = 0.1f;
  RefConst<Shape> car_shape = OffsetCenterOfMassShapeSettings(Vec3(0, -hh, 0), new BoxShape(Vec3(hw, hh, hl))).Create().Get();
  BodyCreationSettings cs(car_shape, RVec3(0, 2, 0), Quat::sIdentity(), EMotionType::Dynamic, L::MOVING);
  cs.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
  cs.mMassPropertiesOverride.mMass = 1500.0f;
  Body *car = bi.CreateBody(cs); bi.AddBody(car->GetID(), EActivation::Activate);

  VehicleConstraintSettings vehicle;
  vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
  float xs[] = { hw, -hw, hw, -hw }, zs[] = { 1.4f, 1.4f, -1.4f, -1.4f };
  for (int i = 0; i < 4; ++i) {
    WheelSettingsWV *w = new WheelSettingsWV;
    w->mPosition = Vec3(xs[i], -0.18f, zs[i]);
    w->mMaxSteerAngle = i < 2 ? DegreesToRadians(30) : 0.0f;
    if (i < 2) w->mMaxHandBrakeTorque = 0.0f;
    w->mRadius = r; w->mWidth = width; w->mSuspensionMinLength = 0.3f; w->mSuspensionMaxLength = 0.5f;
    vehicle.mWheels.push_back(w);
  }
  WheeledVehicleControllerSettings *controller = new WheeledVehicleControllerSettings;
  vehicle.mController = controller;
  controller->mDifferentials.resize(1);
  controller->mDifferentials[0].mLeftWheel = 0;
  controller->mDifferentials[0].mRightWheel = 1;
  vehicle.mAntiRollBars.resize(2);
  vehicle.mAntiRollBars[0].mLeftWheel = 0; vehicle.mAntiRollBars[0].mRightWheel = 1;
  vehicle.mAntiRollBars[1].mLeftWheel = 2; vehicle.mAntiRollBars[1].mRightWheel = 3;
  VehicleConstraint *v = new VehicleConstraint(*car, vehicle);
  v->SetVehicleCollisionTester(new VehicleCollisionTesterCastSphere(L::MOVING, 0.5f * width));
  ps.AddConstraint(v); ps.AddStepListener(v);
  auto *c = static_cast<WheeledVehicleController *>(v->GetController());

  int step = 0;
  auto run = [&](int n, int every) { for (int i = 0; i < n; ++i) { ps.Update(1.0f / 60.0f, 1, &temp, &js); ++step; if (step % every == 0) dump("car", step, bi, car->GetID(), v); } };
    int ev = getenv("EVERY") ? atoi(getenv("EVERY")) : 1;
  run(60, ev);
  c->SetDriverInput(1, 0, 0, 0); bi.ActivateBody(car->GetID());
  run(240, ev);
  c->SetDriverInput(0, 0, 1, 0); bi.ActivateBody(car->GetID());
  run(120, ev);
  c->SetDriverInput(1, 1, 0, 0); bi.ActivateBody(car->GetID());
  run(120, ev);
  return 0;
}
